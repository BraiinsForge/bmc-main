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
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn a_bitcoin_amount_below_a_microbitcoin_keeps_its_digits() {
    assert_eq!(
        BitcoinAmount::from_bitcoin(0.000_000_29).format_value(),
        "0,00000029"
    );
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn a_bitcoin_amount_renders_down_to_the_satoshi() {
    assert_eq!(
        BitcoinAmount::from_bitcoin(0.000_17).format_value(),
        "0,00017000"
    );
}

#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn a_single_satoshi_survives_rendering() {
    assert_eq!(
        BitcoinAmount::from_satoshis(1.0).format_value(),
        "0,00000001"
    );
}

/// A true zero has to stay distinguishable from an amount rounded away.
#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn a_zero_bitcoin_amount_stays_zero() {
    assert_eq!(BitcoinAmount::default().format_value(), "0,00000000");
}

/// Which decoration an amount wears is the caller's, so both stay
/// available and neither changes the number between them.
#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn an_amount_wears_either_its_unit_or_its_sign() {
    let amount = BitcoinAmount::from_bitcoin(0.000_17);
    assert_eq!(amount.format(), "0,00017000 BTC");
    assert_eq!(amount.format_with_sign(), format!("{BITCOIN}0,00017000"));
}

/// The minus belongs ahead of the currency sign, as it does on fiat.
#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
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
fn a_ratio_reads_in_either_scale() {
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
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
fn a_short_length_renders_at_its_own_scale() {
    assert_eq!(Length::from_centimeters(180.0).format_short(0), "180 cm");
    assert_eq!(Mass::from_kilograms(70.0).format(0), "70 kg");
}

/// The operator's units follow the installed snapshot:
/// imperial once one says so, metric again once it is cleared.
#[wasm_test]
#[expect(
    deprecated,
    reason = "the legacy formatters still answer older widgets"
)]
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

mod figures {
    use super::*;
    use crate::figure::Unit;
    use crate::format::{DurationExt, FigureExt};
    use crate::system::SnapshotBuilder;
    use crate::typography::{DEGREE, NBSP};

    fn with_settings(snapshot: SnapshotBuilder, check: impl FnOnce()) {
        let snapshot = snapshot.number_style(crate::system::NumberStyle::FollowLanguage);
        crate::format::tests::with_settings("en-GB", snapshot, check);
    }

    fn text(figure: &Figure) -> String {
        figure
            .format_text()
            .expect("BUG: English writes every quantity")
    }

    fn spaced(digits: &str, unit: &str) -> String {
        [digits, NBSP, unit].concat()
    }

    fn significant(count: usize) -> NonZeroUsize {
        NonZeroUsize::new(count).expect("BUG: a test counts at least one digit")
    }

    #[wasm_test]
    fn the_owners_unit_system_picks_the_unit() {
        let length = Length::from_kilometers(420.0);
        let mass = Mass::from_kilograms(72.0);
        let speed = Speed::from_kilometers_per_hour(100.0);

        with_settings(
            SnapshotBuilder::new().unit_system(UnitSystem::Metric),
            || {
                assert_eq!(text(&length.figure(1)), spaced("420.0", "km"));
                assert_eq!(text(&mass.figure(1)), spaced("72.0", "kg"));
                assert_eq!(text(&speed.figure(1)), spaced("100.0", "km/h"));
                assert_eq!(text(&speed.figure_wind(1)), spaced("27.8", "m/s"));
            },
        );
        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(
                text(&length.figure(0)),
                spaced("420", "km"),
                "metric by default"
            );
        });
        with_settings(
            SnapshotBuilder::new().unit_system(UnitSystem::Imperial),
            || {
                assert_eq!(text(&length.figure(3)), spaced("260.976", "mi"));
                assert_eq!(text(&mass.figure(1)), spaced("158.7", "lb"));
                assert_eq!(text(&speed.figure(3)), spaced("62.137", "mph"));
                assert_eq!(text(&speed.figure_wind(1)), spaced("62.1", "mph"));
            },
        );
    }

    #[wasm_test]
    fn a_short_length_is_in_centimetres_or_in_feet_and_inches() {
        let short = |centimeters| Length::from_centimeters(centimeters).format_measured(1);

        with_settings(
            SnapshotBuilder::new().unit_system(UnitSystem::Metric),
            || assert_eq!(short(182.5), Some(spaced("182.5", "cm"))),
        );
        with_settings(
            SnapshotBuilder::new().unit_system(UnitSystem::Imperial),
            || {
                assert_eq!(
                    short(180.0),
                    Some(format!("5{PRIME}{NBSP}11{DOUBLE_PRIME}"))
                );
                assert_eq!(short(182.0), Some(format!("6{PRIME}{NBSP}0{DOUBLE_PRIME}")));
                assert_eq!(short(f64::NAN), None);
            },
        );
    }

    #[wasm_test]
    fn a_duration_is_its_largest_part_and_the_one_below() {
        let written = |duration: Duration| {
            let joined = duration
                .format_joined(Width::Narrow)
                .expect("BUG: English writes a duration");
            joined.text()
        };

        with_settings(SnapshotBuilder::new(), || {
            let days = Duration::from_hours(2 * 24);
            let minutes = Duration::from_mins(57);
            assert_eq!(
                written(days + Duration::from_hours(3) + minutes),
                format!("2d{NBSP}3h")
            );
            assert_eq!(written(days + minutes), format!("2d{NBSP}0h"));
            assert_eq!(
                written(Duration::from_hours(3) + minutes),
                format!("3h{NBSP}57m")
            );
            assert_eq!(written(Duration::from_hours(3)), format!("3h{NBSP}0m"));
            assert_eq!(written(minutes), "57m");
            assert_eq!(
                written(Duration::from_secs(59)),
                "0m",
                "seconds are dropped"
            );
        });
    }

    #[wasm_test]
    fn a_short_duration_takes_each_parts_plural() {
        let written = |duration: Duration| {
            let joined = duration
                .format_joined(Width::Short)
                .expect("BUG: English writes a short duration");
            joined.text()
        };

        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(
                written(Duration::from_hours(2 * 24 + 3)),
                format!("2{NBSP}days{NBSP}3{NBSP}hr")
            );
            assert_eq!(
                written(Duration::from_hours(24)),
                format!("1{NBSP}day{NBSP}0{NBSP}hr")
            );
        });
    }

    #[wasm_test]
    fn an_orbits_speed_is_in_kilometres_per_second_whatever_the_owners_units() {
        let orbit = Speed::from_kilometers_per_hour(27_600.0);
        with_settings(
            SnapshotBuilder::new().unit_system(UnitSystem::Imperial),
            || {
                assert_eq!(text(&orbit.figure_orbital(2)), spaced("7.67", "km/s"));
            },
        );
    }

    #[wasm_test]
    fn the_owners_degrees_reach_every_temperature_but_a_hardware_one() {
        let room = Temperature::from_celsius(20.0);
        with_settings(
            SnapshotBuilder::new().temperature_unit(TemperatureUnit::Fahrenheit),
            || {
                assert_eq!(text(&room.figure(0)), format!("68{DEGREE}F"));
                assert_eq!(text(&room.figure_bare(1)), format!("68.0{DEGREE}"));
                assert_eq!(text(&room.figure_celsius(1)), format!("20.0{DEGREE}C"));
                assert_eq!(
                    text(&Temperature::from_celsius(-7.75).figure(1)),
                    format!("18.1{DEGREE}F"),
                    "18.05 rounds away from zero"
                );
            },
        );
        with_settings(
            SnapshotBuilder::new().temperature_unit(TemperatureUnit::Celsius),
            || {
                assert_eq!(text(&room.figure(0)), format!("20{DEGREE}C"));
                assert_eq!(text(&room.figure_bare(0)), format!("20{DEGREE}"));
            },
        );
        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(
                text(&room.figure(0)),
                format!("20{DEGREE}C"),
                "Celsius by default"
            );
        });
    }

    #[wasm_test]
    fn an_si_figure_takes_the_prefix_it_reads_best_in() {
        let power = |watts| text(&ElectricPower::from_watts(watts).figure_si(significant(3)));
        let hashrate =
            |thps| text(&Hashrate::from_terahashes_per_second(thps).figure_si(significant(3)));

        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(power(60.0), spaced("60.0", "W"));
            assert_eq!(power(13_200.0), spaced("13.2", "kW"));
            assert_eq!(power(2.5e12), spaced("2.50", "TW"));
            assert_eq!(hashrate(0.5), spaced("500", "GH/s"));
            assert_eq!(hashrate(16_500.0), spaced("16.5", "PH/s"));
            assert_eq!(
                hashrate(999.9),
                spaced("1.00", "PH/s"),
                "rounding to a thousand takes the next prefix"
            );
            assert_eq!(
                text(&Hashrate::from_si(999.5, SiPrefix::Mega).figure_si(significant(3))),
                spaced("1.00", "GH/s"),
                "the mantissa carries with its prefix"
            );
        });
    }

    #[wasm_test]
    fn a_hashrate_names_the_prefix_its_figure_is_written_in() {
        for (thps, sig_figs, prefix) in [
            (0.0, 3, SiPrefix::One),
            (0.5, 3, SiPrefix::Giga),
            (999.94, 4, SiPrefix::Tera),
            (999.96, 4, SiPrefix::Peta),
            (999.96, 5, SiPrefix::Tera),
            (1e12, 3, SiPrefix::Yotta),
        ] {
            let hashrate = Hashrate::from_terahashes_per_second(thps);
            let sig_figs = significant(sig_figs);
            assert_eq!(
                hashrate.si_prefix(sig_figs),
                prefix,
                "{thps} TH/s at {sig_figs} digits"
            );
            assert_eq!(
                hashrate.figure_si(sig_figs).unit,
                Unit::Measure(super::super::hashes_per_second(prefix)),
                "{thps} TH/s at {sig_figs} digits"
            );
        }
    }

    #[wasm_test]
    fn a_half_in_terahashes_rounds_up_as_given() {
        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(
                text(&Hashrate::from_terahashes_per_second(131.95).figure_si(significant(4))),
                spaced("132.0", "TH/s")
            );
        });
    }

    #[wasm_test]
    fn more_significant_figures_than_the_wire_carries_are_no_figure() {
        let figure = ElectricPower::from_watts(13_200.0).figure_si(NonZeroUsize::MAX);
        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(figure.format(), None);
        });
    }

    #[wasm_test]
    fn significant_digits_are_counted_after_rounding() {
        let power = |watts| text(&ElectricPower::from_watts(watts).figure_si(significant(3)));

        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(power(9.994), spaced("9.99", "W"));
            assert_eq!(power(9.996), spaced("10.0", "W"));
            assert_eq!(power(99.96), spaced("100", "W"));
            assert_eq!(power(-9.996), spaced("-10.0", "W"));
            assert_eq!(power(0.0), spaced("0.00", "W"));
        });
    }

    /// A half given in percent rounds up rather than losing it to the fraction.
    #[wasm_test]
    fn a_percent_half_rounds_up_as_given() {
        let percent = |ratio: Ratio, decimals| text(&ratio.figure(decimals));

        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(percent(Ratio::from_percent(56.5), 0), "57%");
            assert_eq!(percent(Ratio::from_percent(7.25), 1), "7.3%");
        });
    }

    /// Told by the request, as English writes a kilowatt alike either way.
    #[wasm_test]
    fn a_prefixed_watt_is_the_unit_cldr_names_whole() {
        let unit = |watts| {
            ElectricPower::from_watts(watts)
                .figure_si(significant(3))
                .unit
        };
        let whole = |id| Unit::Measure(Part::cldr(id).into());

        assert_eq!(unit(13.2e3), whole(CldrUnit::PowerKilowatt));
        assert_eq!(unit(13.2e6), whole(CldrUnit::PowerMegawatt));
        assert_eq!(unit(13.2e9), whole(CldrUnit::PowerGigawatt));
    }

    #[wasm_test]
    fn mining_and_percent_figures_are_written_in_their_units() {
        with_settings(SnapshotBuilder::new(), || {
            assert_eq!(
                text(&Hashrate::from_terahashes_per_second(17.08).figure(2)),
                spaced("17.08", "TH/s")
            );
            assert_eq!(
                text(&Hashrate::from_terahashes_per_second(17.08).figure_si(significant(4))),
                spaced("17.08", "TH/s")
            );
            assert_eq!(
                text(&ElectricPower::from_watts(60.0).figure(1)),
                spaced("60.0", "W")
            );
            assert_eq!(
                text(&MiningEfficiency::from_joules_per_terahash(17.5).figure(1)),
                spaced("17.5", "J/TH")
            );
            assert_eq!(
                text(&Hashvalue::from_satoshis_per_terahash_day(70.0).figure(2)),
                spaced("70.00", "sat/TH/d")
            );
            assert_eq!(text(&Ratio::from_percent(4.5).figure(2)), "4.50%");
        });
    }
}
