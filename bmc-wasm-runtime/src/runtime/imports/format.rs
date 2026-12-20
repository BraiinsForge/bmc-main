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

//! Guest imports that write dates, figures and units as the owner and the language ask.

use anyhow::Result;
use bmc_wasm_protocol::date_text::{
    DateLayout, DateShape, NameWidth, TimePrecision, encode_time_parts, write_date,
    write_date_range, write_date_time, write_time_parts,
};
use bmc_wasm_protocol::figure::{
    FIGURE_REQUEST_MAX_LEN, UNIT_LIST_MAX_LEN, decode_figure, decode_unit_list, encode_affixed,
    encode_list_text,
};
use bmc_wasm_protocol::system::{NumberFormat, TemperatureUnit, UnitSystem};
use bmc_wasm_protocol::time::{CalendarDate, LocalDateTime};
use wasmi::{Caller, Linker};

use crate::host_api::HostState;

use super::super::memory::{read_bytes, write_bytes_to_wasm, write_to_wasm};
use super::super::time::format_number_with_prefs;

pub(super) fn register(linker: &mut Linker<HostState>) -> Result<()> {
    register_date_shape_imports(linker)?;
    register_figure_import(linker)?;
    register_unit_list_import(linker)?;
    register_number_format_import(linker)?;
    register_speed_format_import(linker)?;
    register_distance_format_import(linker)?;
    register_temperature_format_import(linker)?;
    Ok(())
}

/// Dates and times by shape, as the owner's layout and the device language ask.
///
/// Each writes at most `out_len` bytes and returns the full length,
/// or -1 for a day, a time, a shape, a width or a precision it does not know, for a year past 9999,
/// and for a range of a shape and width not written yet.
fn register_date_shape_imports(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_date_by_shape",
        |mut caller: Caller<'_, HostState>,
         year: u32,
         month: u32,
         day: u32,
         shape: u32,
         width: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            match date_by_shape(caller.data(), (year, month, day), shape, width) {
                Some(text) => write_to_wasm(&mut caller, &text, out_ptr, out_len),
                None => -1,
            }
        },
    )?;

    linker.func_wrap(
        "env",
        "host_format_date_range",
        |mut caller: Caller<'_, HostState>,
         start_year: u32,
         start_month: u32,
         start_day: u32,
         end_year: u32,
         end_month: u32,
         end_day: u32,
         shape: u32,
         width: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let start = (start_year, start_month, start_day);
            let end = (end_year, end_month, end_day);
            match date_range(caller.data(), start, end, shape, width) {
                Some(text) => write_to_wasm(&mut caller, &text, out_ptr, out_len),
                None => -1,
            }
        },
    )?;

    linker.func_wrap(
        "env",
        "host_format_time_parts",
        |mut caller: Caller<'_, HostState>,
         hour: u32,
         minute: u32,
         second: u32,
         precision: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            match time_parts(caller.data(), (hour, minute, second), precision) {
                Some(bytes) => write_bytes_to_wasm(&mut caller, &bytes, out_ptr, out_len),
                None => -1,
            }
        },
    )?;

    linker.func_wrap(
        "env",
        "host_format_date_time",
        |mut caller: Caller<'_, HostState>,
         year: u32,
         month: u32,
         day: u32,
         hour: u32,
         minute: u32,
         second: u32,
         shape: u32,
         width: u32,
         precision: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let at = ((year, month, day), (hour, minute, second));
            match date_time(caller.data(), at, shape, width, precision) {
                Some(text) => write_to_wasm(&mut caller, &text, out_ptr, out_len),
                None => -1,
            }
        },
    )?;

    Ok(())
}

/// A day as the guest names it: year, month and day.
type GuestDay = (u32, u32, u32);

fn date_by_shape(state: &HostState, day: GuestDay, shape: u32, width: u32) -> Option<String> {
    write_date(
        &state.host_intl,
        bound_date_layout(state),
        calendar_date(day)?,
        DateShape::try_from(shape).ok()?,
        NameWidth::try_from(width).ok()?,
    )
}

fn date_range(
    state: &HostState,
    start: GuestDay,
    end: GuestDay,
    shape: u32,
    width: u32,
) -> Option<String> {
    write_date_range(
        &state.host_intl,
        bound_date_layout(state),
        calendar_date(start)?,
        calendar_date(end)?,
        DateShape::try_from(shape).ok()?,
        NameWidth::try_from(width).ok()?,
    )
}

/// A time of day as the guest names it: hour, minute and second.
type GuestTime = (u32, u32, u32);

fn time_parts(
    state: &HostState,
    (hour, minute, second): GuestTime,
    precision: u32,
) -> Option<Vec<u8>> {
    let parts = write_time_parts(
        &state.host_intl,
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
        u8::try_from(second).ok()?,
        state.system.snapshot().settings.time_format,
        TimePrecision::try_from(precision).ok()?,
    )?;
    encode_time_parts(&parts)
}

fn date_time(
    state: &HostState,
    (day, (hour, minute, second)): (GuestDay, GuestTime),
    shape: u32,
    width: u32,
    precision: u32,
) -> Option<String> {
    let date = calendar_date(day)?;
    let at = LocalDateTime {
        year: date.year,
        month: date.month,
        day: date.day,
        hour: u8::try_from(hour).ok()?,
        minute: u8::try_from(minute).ok()?,
        second: u8::try_from(second).ok()?,
        weekday: date.weekday,
    };
    write_date_time(
        &state.host_intl,
        bound_date_layout(state),
        at,
        state.system.snapshot().settings.time_format,
        DateShape::try_from(shape).ok()?,
        NameWidth::try_from(width).ok()?,
        TimePrecision::try_from(precision).ok()?,
    )
}

fn calendar_date((year, month, day): GuestDay) -> Option<CalendarDate> {
    CalendarDate::new(
        u16::try_from(year).ok()?,
        u8::try_from(month).ok()?,
        u8::try_from(day).ok()?,
    )
}

fn bound_date_layout(state: &HostState) -> DateLayout {
    state.system.snapshot().settings.date_format.into()
}

/// The fixed number format for the imports that take only those.
fn fixed_number_format(state: &HostState) -> NumberFormat {
    state
        .system
        .snapshot()
        .settings
        .fixed_number_format(&state.host_intl)
}

fn register_figure_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_figure",
        |mut caller: Caller<'_, HostState>,
         figure_ptr: u32,
         figure_len: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            match figure(&caller, figure_ptr, figure_len) {
                Some(affixed) => write_bytes_to_wasm(&mut caller, &affixed, out_ptr, out_len),
                None => -1,
            }
        },
    )?;

    Ok(())
}

/// The encoded answer to the encoded figure at `ptr`,
/// in the language the runtime holds and by the owner's number style.
/// `None` for a figure longer than the host reads or bytes outside the guest's memory,
/// bytes that are no figure, a figure the language does not write,
/// and an answer longer than its layout carries.
fn figure(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> Option<Vec<u8>> {
    // Refused before the copy: the guest names the length.
    if usize::try_from(len).map_or(true, |len| len > FIGURE_REQUEST_MAX_LEN) {
        return None;
    }
    let asked = decode_figure(&read_bytes(caller, ptr, len)?)?;
    let state = caller.data();
    let numbers = state.system.snapshot().settings.number_format.into();
    encode_affixed(&state.host_intl.figure(&asked, numbers)?)
}

fn register_unit_list_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_format_unit_list",
        |mut caller: Caller<'_, HostState>,
         units_ptr: u32,
         units_len: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            match unit_list(&caller, units_ptr, units_len) {
                Some(text) => write_bytes_to_wasm(&mut caller, &text, out_ptr, out_len),
                None => -1,
            }
        },
    )?;

    Ok(())
}

/// What the language the runtime holds writes around the encoded units at `ptr`, encoded.
/// `None` for a length no list has or bytes outside the guest's memory,
/// bytes that are no list, and text longer than its layout carries.
fn unit_list(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> Option<Vec<u8>> {
    // Refused before the copy: the guest names the length, and no list is longer.
    if usize::try_from(len).map_or(true, |len| len > UNIT_LIST_MAX_LEN) {
        return None;
    }
    let units = decode_unit_list(&read_bytes(caller, ptr, len)?)?;
    encode_list_text(&caller.data().host_intl.unit_list(&units.0))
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
