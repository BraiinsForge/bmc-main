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

//! Guest imports that write figures as the owner asks.

use anyhow::Result;
use bmc_wasm_protocol::system::{NumberFormat, TemperatureUnit, UnitSystem};
use wasmi::{Caller, Linker};

use crate::host_api::HostState;

use super::super::memory::write_to_wasm;
use super::super::time::format_number_with_prefs;

pub(super) fn register(linker: &mut Linker<HostState>) -> Result<()> {
    register_number_format_import(linker)?;
    register_speed_format_import(linker)?;
    register_distance_format_import(linker)?;
    register_temperature_format_import(linker)?;
    Ok(())
}

/// The fixed number format for the imports that take only those.
fn fixed_number_format(state: &HostState) -> NumberFormat {
    state
        .system
        .snapshot()
        .settings
        .fixed_number_format(&state.host_intl)
}

fn register_number_format_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_number",
        |mut caller: Caller<'_, HostState>,
         value: f64,
         decimals: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let number_format = fixed_number_format(caller.data());
            let formatted = format_number_with_prefs(number_format, value, decimals);
            write_to_wasm(&mut caller, &formatted, out_ptr, out_len)
        },
    )?;

    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MetricSpeedUnit {
    KmH,
    Ms,
}

impl From<u32> for MetricSpeedUnit {
    fn from(tag: u32) -> Self {
        match tag {
            1 => Self::Ms,
            _ => Self::KmH,
        }
    }
}

fn format_speed_with_prefs(
    number_format: NumberFormat,
    unit_system: UnitSystem,
    value_kmh: f64,
    decimals: u32,
    metric_unit: MetricSpeedUnit,
) -> String {
    let metric_unit = match metric_unit {
        MetricSpeedUnit::KmH => bmc_shared_utils::unit_system::MetricSpeedUnit::KmH,
        MetricSpeedUnit::Ms => bmc_shared_utils::unit_system::MetricSpeedUnit::Ms,
    };
    bmc_shared_utils::unit_system::UnitSystem::from(unit_system).format_speed(
        number_format.into(),
        value_kmh,
        decimals as usize,
        metric_unit,
    )
}

fn register_speed_format_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_speed",
        |mut caller: Caller<'_, HostState>,
         value: f64,
         decimals: u32,
         metric_unit: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            // Pull the two `Copy` enums out into locals so the snapshot borrow
            // drops before `format_number_with_prefs` allocates — avoids cloning
            // the timezone String on every speed-format call.
            let (number_format, unit_system) = (
                fixed_number_format(caller.data()),
                caller.data().system.snapshot().settings.unit_system,
            );
            let formatted = format_speed_with_prefs(
                number_format,
                unit_system,
                value,
                decimals,
                MetricSpeedUnit::from(metric_unit),
            );
            write_to_wasm(&mut caller, &formatted, out_ptr, out_len)
        },
    )?;

    Ok(())
}

#[cfg(test)]
mod speed_format_tests {
    use super::*;

    #[test]
    fn metric_kmh_keeps_value_and_suffix() {
        let s = format_speed_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            UnitSystem::Metric,
            12.6,
            1,
            MetricSpeedUnit::KmH,
        );
        assert_eq!(s, "12,6 km/h");
    }

    #[test]
    fn metric_ms_divides_by_3_6_and_labels_ms() {
        // 12.6 km/h -> 3.5 m/s
        let s = format_speed_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            UnitSystem::Metric,
            12.6,
            1,
            MetricSpeedUnit::Ms,
        );
        assert_eq!(s, "3,5 m/s");
    }

    #[test]
    fn imperial_is_mph_regardless_of_metric_unit() {
        let kmh = format_speed_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            UnitSystem::Imperial,
            100.0,
            0,
            MetricSpeedUnit::KmH,
        );
        let ms = format_speed_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            UnitSystem::Imperial,
            100.0,
            0,
            MetricSpeedUnit::Ms,
        );
        assert_eq!(kmh, "62 mph");
        assert_eq!(ms, "62 mph");
    }
}

fn format_distance_with_prefs(
    number_format: NumberFormat,
    unit_system: UnitSystem,
    value_km: f64,
    decimals: u32,
) -> String {
    bmc_shared_utils::unit_system::UnitSystem::from(unit_system).format_distance(
        number_format.into(),
        value_km,
        decimals as usize,
    )
}

fn register_distance_format_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_distance",
        |mut caller: Caller<'_, HostState>,
         value: f64,
         decimals: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let (number_format, unit_system) = (
                fixed_number_format(caller.data()),
                caller.data().system.snapshot().settings.unit_system,
            );
            let formatted = format_distance_with_prefs(number_format, unit_system, value, decimals);
            write_to_wasm(&mut caller, &formatted, out_ptr, out_len)
        },
    )?;

    Ok(())
}

#[cfg(test)]
mod distance_format_tests {
    use super::*;

    #[test]
    fn metric_keeps_kilometers() {
        let s = format_distance_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            UnitSystem::Metric,
            420.0,
            0,
        );
        assert_eq!(s, "420 km");
    }

    #[test]
    fn imperial_converts_to_miles() {
        // 420 km -> ~261 mi.
        let s = format_distance_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            UnitSystem::Imperial,
            420.0,
            0,
        );
        assert_eq!(s, "261 mi");
    }
}

fn format_temperature_with_prefs(
    number_format: NumberFormat,
    temperature_unit: TemperatureUnit,
    value_c: f64,
    decimals: u32,
    show_unit: bool,
) -> String {
    bmc_shared_utils::temperature::TemperatureUnit::from(temperature_unit).format(
        number_format.into(),
        value_c,
        decimals as usize,
        show_unit,
    )
}

fn register_temperature_format_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_temperature",
        |mut caller: Caller<'_, HostState>,
         value: f64,
         decimals: u32,
         show_unit: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let (number_format, temperature_unit) = (
                fixed_number_format(caller.data()),
                caller.data().system.snapshot().settings.temperature_unit,
            );
            let formatted = format_temperature_with_prefs(
                number_format,
                temperature_unit,
                value,
                decimals,
                show_unit != 0,
            );
            write_to_wasm(&mut caller, &formatted, out_ptr, out_len)
        },
    )?;

    Ok(())
}

#[cfg(test)]
mod temperature_format_tests {
    use bmc_shared_utils::typography::DEGREE;

    use super::*;

    #[test]
    fn celsius_with_unit_keeps_scale_letter_and_space() {
        let s = format_temperature_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            TemperatureUnit::Celsius,
            20.5,
            1,
            true,
        );
        assert_eq!(s, format!("20,5 {DEGREE}C"));
    }

    #[test]
    fn fahrenheit_converts_and_labels() {
        let s = format_temperature_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            TemperatureUnit::Fahrenheit,
            20.0,
            0,
            true,
        );
        assert_eq!(s, format!("68 {DEGREE}F"));
    }

    #[test]
    fn degree_only_drops_scale_letter_and_space() {
        let celsius = format_temperature_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            TemperatureUnit::Celsius,
            20.0,
            0,
            false,
        );
        let fahrenheit = format_temperature_with_prefs(
            NumberFormat::SpaceGroupCommaDecimal,
            TemperatureUnit::Fahrenheit,
            20.0,
            0,
            false,
        );
        assert_eq!(celsius, format!("20{DEGREE}"));
        assert_eq!(fahrenheit, format!("68{DEGREE}"));
    }
}
