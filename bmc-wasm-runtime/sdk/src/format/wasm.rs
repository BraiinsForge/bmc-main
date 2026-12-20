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

use bmc_wasm_protocol::date_text::{
    DateShape, NameWidth, TimePiece, TimePrecision, decode_time_parts,
};
use bmc_wasm_protocol::figure::{
    Affixed, Figure, ListText, UnitList, decode_affixed, decode_list_text, encode_figure,
    encode_unit_list,
};

use super::{FormatTextProvider, FormatZoneOffsetProvider};
use crate::calendar::{CalendarDate, LocalDateTime};
use crate::tz::Tz;

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn host_format_number(value: f64, decimals: u32, out_ptr: *mut u8, out_len: u32) -> i32;
    fn host_format_speed(
        value: f64,
        decimals: u32,
        metric_unit: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_temperature(
        value: f64,
        decimals: u32,
        show_unit: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_distance(value: f64, decimals: u32, out_ptr: *mut u8, out_len: u32) -> i32;
    fn host_format_date(
        timestamp: i64,
        fmt_ptr: *const u8,
        fmt_len: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_date_by_shape(
        year: u32,
        month: u32,
        day: u32,
        shape: u32,
        width: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_date_range(
        start_year: u32,
        start_month: u32,
        start_day: u32,
        end_year: u32,
        end_month: u32,
        end_day: u32,
        shape: u32,
        width: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_time_parts(
        hour: u32,
        minute: u32,
        second: u32,
        precision: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_date_time(
        year: u32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        shape: u32,
        width: u32,
        precision: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_figure(
        figure_ptr: *const u8,
        figure_len: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    fn host_format_unit_list(
        units_ptr: *const u8,
        units_len: u32,
        out_ptr: *mut u8,
        out_len: u32,
    ) -> i32;
    /// Resolve `(tz_name, unix_secs)` to the UTC offset in seconds.
    /// Returns `i32::MIN` when the name is not in the supported timezone list.
    fn host_resolve_tz(name_ptr: *const u8, name_len: u32, unix_secs: i64) -> i32;
}

/// Sentinel returned by `host_resolve_tz` for unknown IANA names.
/// Real UTC offsets are bounded to ±14 hours, so this value never collides.
const TZ_UNKNOWN: i32 = i32::MIN;

/// Read a host formatting result from a 64-byte stack buffer.
fn read_host_buf(buf: &[u8; 64], len: i32) -> String {
    let Some(len) = usize::try_from(len).ok().filter(|&len| len > 0) else {
        return String::new();
    };
    String::from_utf8_lossy(&buf[..len.min(buf.len())]).into_owned()
}

/// Fits most dates and figures in one host call,
/// and a longer one costs a second.
const READ_HINT: usize = 64;

pub(super) struct Host;

impl FormatTextProvider for Host {
    fn number(value: f64, decimals: u32) -> String {
        let mut buf = [0_u8; 64];
        let len = unsafe {
            host_format_number(value, decimals, buf.as_mut_ptr(), crate::ffi_u32(buf.len()))
        };
        read_host_buf(&buf, len)
    }

    fn speed(value: f64, decimals: u32, metric_unit: u32) -> String {
        let mut buf = [0_u8; 64];
        let len = unsafe {
            host_format_speed(
                value,
                decimals,
                metric_unit,
                buf.as_mut_ptr(),
                crate::ffi_u32(buf.len()),
            )
        };
        read_host_buf(&buf, len)
    }

    fn distance(value: f64, decimals: u32) -> String {
        let mut buf = [0_u8; 64];
        let len = unsafe {
            host_format_distance(value, decimals, buf.as_mut_ptr(), crate::ffi_u32(buf.len()))
        };
        read_host_buf(&buf, len)
    }

    fn temperature(value: f64, decimals: u32, show_unit: u32) -> String {
        let mut buf = [0_u8; 64];
        let len = unsafe {
            host_format_temperature(
                value,
                decimals,
                show_unit,
                buf.as_mut_ptr(),
                crate::ffi_u32(buf.len()),
            )
        };
        read_host_buf(&buf, len)
    }

    fn strftime(timestamp: i64, format: &str) -> String {
        let mut buf = [0_u8; 64];
        let len = unsafe {
            host_format_date(
                timestamp,
                format.as_ptr(),
                crate::ffi_u32(format.len()),
                buf.as_mut_ptr(),
                crate::ffi_u32(buf.len()),
            )
        };
        read_host_buf(&buf, len)
    }

    fn date(date: CalendarDate, shape: DateShape, width: NameWidth) -> Option<String> {
        crate::read_host_string(READ_HINT, |out_ptr, out_len| unsafe {
            host_format_date_by_shape(
                u32::from(date.year),
                u32::from(date.month),
                u32::from(date.day),
                shape as u32,
                width as u32,
                out_ptr,
                out_len,
            )
        })
    }

    fn date_range(
        start: CalendarDate,
        end: CalendarDate,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        crate::read_host_string(READ_HINT, |out_ptr, out_len| unsafe {
            host_format_date_range(
                u32::from(start.year),
                u32::from(start.month),
                u32::from(start.day),
                u32::from(end.year),
                u32::from(end.month),
                u32::from(end.day),
                shape as u32,
                width as u32,
                out_ptr,
                out_len,
            )
        })
    }

    fn time_parts(
        hour: u8,
        minute: u8,
        second: u8,
        precision: TimePrecision,
    ) -> Option<Vec<TimePiece>> {
        let bytes = crate::read_host_bytes(READ_HINT, |out_ptr, out_len| unsafe {
            host_format_time_parts(
                u32::from(hour),
                u32::from(minute),
                u32::from(second),
                precision as u32,
                out_ptr,
                out_len,
            )
        })?;
        decode_time_parts(&bytes)
    }

    fn date_time(
        at: LocalDateTime,
        shape: DateShape,
        width: NameWidth,
        precision: TimePrecision,
    ) -> Option<String> {
        crate::read_host_string(READ_HINT, |out_ptr, out_len| unsafe {
            host_format_date_time(
                u32::from(at.year),
                u32::from(at.month),
                u32::from(at.day),
                u32::from(at.hour),
                u32::from(at.minute),
                u32::from(at.second),
                shape as u32,
                width as u32,
                precision as u32,
                out_ptr,
                out_len,
            )
        })
    }

    fn figure(figure: &Figure) -> Option<Affixed> {
        let asked = encode_figure(figure)?;
        let bytes = crate::read_host_bytes(READ_HINT, |out_ptr, out_len| unsafe {
            host_format_figure(
                asked.as_ptr(),
                crate::ffi_u32(asked.len()),
                out_ptr,
                out_len,
            )
        })?;
        decode_affixed(&bytes)
    }

    fn unit_list(units: &UnitList) -> Option<ListText> {
        let asked = encode_unit_list(units)?;
        let bytes = crate::read_host_bytes(READ_HINT, |out_ptr, out_len| unsafe {
            host_format_unit_list(
                asked.as_ptr(),
                crate::ffi_u32(asked.len()),
                out_ptr,
                out_len,
            )
        })?;
        decode_list_text(&bytes)
    }
}

impl FormatZoneOffsetProvider for Host {
    fn zone_offset(tz: &Tz, unix_secs: i64) -> Option<i32> {
        let name = tz.iana().as_bytes();
        let offset =
            unsafe { host_resolve_tz(name.as_ptr(), crate::ffi_u32(name.len()), unix_secs) };
        if offset == TZ_UNKNOWN {
            None
        } else {
            Some(offset)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::read_host_buf;
    use crate::wasm_test;

    #[wasm_test]
    fn read_host_buf_empty() {
        let buf = [0_u8; 64];
        assert_eq!(read_host_buf(&buf, 0), "");
        assert_eq!(read_host_buf(&buf, -1), "");
    }

    #[wasm_test]
    fn read_host_buf_valid() {
        let mut buf = [0_u8; 64];
        buf[..5].copy_from_slice(b"hello");
        assert_eq!(read_host_buf(&buf, 5), "hello");
    }

    #[wasm_test]
    fn read_host_buf_clamped() {
        let mut buf = [0_u8; 64];
        buf.fill(b'x');
        assert_eq!(read_host_buf(&buf, 100), "x".repeat(64));
    }
}
