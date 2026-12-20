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

// The host runs the same core, so native output matches the device.

use bmc_shared_utils::number_format::NumberFormat;
use bmc_shared_utils::temperature::TemperatureUnit;
use bmc_shared_utils::unit_system::UnitSystem;
use bmc_wasm_protocol::date_text::{self, DateShape, NameWidth, TimePiece, TimePrecision};
use bmc_wasm_protocol::figure::{
    Affixed, FIGURE_REQUEST_MAX_LEN, Figure, ListText, UnitList, decode_affixed, decode_figure,
    decode_list_text, decode_unit_list, encode_affixed, encode_figure, encode_list_text,
    encode_unit_list,
};

use super::{FormatTextProvider, FormatZoneOffsetProvider};
use crate::calendar::{CalendarDate, LocalDateTime};
use crate::tz::Tz;

fn number_format() -> NumberFormat {
    let style = crate::system::current().number_style().unwrap_or_default();
    intl().fixed_number_format(style.into())
}

fn temperature_unit() -> TemperatureUnit {
    crate::system::current()
        .temperature_unit()
        .map(TemperatureUnit::from)
        .unwrap_or_default()
}

fn unit_system() -> UnitSystem {
    crate::system::current()
        .unit_system()
        .map(UnitSystem::from)
        .unwrap_or_default()
}

pub(super) struct Host;

impl FormatTextProvider for Host {
    fn number(value: f64, decimals: u32) -> String {
        number_format().format_number(value, decimals as usize)
    }

    fn speed(value: f64, decimals: u32, metric_unit: u32) -> String {
        use bmc_shared_utils::unit_system::MetricSpeedUnit;
        let metric_unit = if metric_unit == 1 {
            MetricSpeedUnit::Ms
        } else {
            MetricSpeedUnit::KmH
        };
        unit_system().format_speed(number_format(), value, decimals as usize, metric_unit)
    }

    fn distance(value: f64, decimals: u32) -> String {
        unit_system().format_distance(number_format(), value, decimals as usize)
    }

    fn temperature(value: f64, decimals: u32, show_unit: u32) -> String {
        temperature_unit().format(number_format(), value, decimals as usize, show_unit != 0)
    }

    fn strftime(timestamp: i64, format: &str) -> String {
        bmc_wasm_protocol::time::strftime_utc(timestamp, format).unwrap_or_default()
    }

    fn date(date: CalendarDate, shape: DateShape, width: NameWidth) -> Option<String> {
        date_text::write_date(&intl(), date_layout(), date, shape, width)
    }

    fn date_range(
        start: CalendarDate,
        end: CalendarDate,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        date_text::write_date_range(&intl(), date_layout(), start, end, shape, width)
    }

    fn time_parts(
        hour: u8,
        minute: u8,
        second: u8,
        precision: TimePrecision,
    ) -> Option<Vec<TimePiece>> {
        let clock = crate::system::current().time_format().unwrap_or_default();
        date_text::write_time_parts(&intl(), hour, minute, second, clock, precision)
    }

    fn date_time(
        at: LocalDateTime,
        shape: DateShape,
        width: NameWidth,
        precision: TimePrecision,
    ) -> Option<String> {
        let clock = crate::system::current().time_format().unwrap_or_default();
        date_text::write_date_time(&intl(), date_layout(), at, clock, shape, width, precision)
    }

    fn figure(figure: &Figure) -> Option<Affixed> {
        // Through the bytes a device asks and answers with,
        // to refuse a figure it would not read or an answer it could not carry.
        let asked = encode_figure(figure)?;
        if asked.len() > FIGURE_REQUEST_MAX_LEN {
            return None;
        }
        let numbers = crate::system::current().number_style().unwrap_or_default();
        let written = intl().figure(&decode_figure(&asked)?, numbers.into())?;
        decode_affixed(&encode_affixed(&written)?)
    }

    fn unit_list(units: &UnitList) -> Option<ListText> {
        // Through the bytes a device asks and answers with,
        // to refuse a list it could not carry.
        let units = decode_unit_list(&encode_unit_list(units)?)?;
        decode_list_text(&encode_list_text(&intl().unit_list(&units.0))?)
    }
}

/// The device language's formatter, as the host holds it.
fn intl() -> std::sync::Arc<bmc_intl::Intl> {
    let language = crate::system::current()
        .language()
        .and_then(|tag| bmc_intl::Language::parse(tag).ok())
        .unwrap_or_default();
    bmc_intl::shared_formatter(language)
}

fn date_layout() -> date_text::DateLayout {
    crate::system::current()
        .date_layout()
        .unwrap_or_default()
        .into()
}

impl FormatZoneOffsetProvider for Host {
    fn zone_offset(tz: &Tz, unix_secs: i64) -> Option<i32> {
        bmc_wasm_protocol::time::zone_offset_secs(unix_secs, tz.iana())
    }
}
