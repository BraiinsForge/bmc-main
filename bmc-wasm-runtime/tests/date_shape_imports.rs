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

//! A widget asking the host for a date by shape reads what native SDK builds write,
//! as both call the same core: the bytes through each import match the core's answer
//! under the settings and the language the runtime holds.

use core::fmt::Write;

use bmc_intl::{Language, Translations};
use bmc_ui::{DisplayShape, ViewportShape};
use bmc_wasm_protocol::date_text::{
    DateShape, NameWidth, TimePrecision, encode_time_parts, write_date, write_date_range,
    write_date_time, write_time_parts,
};
use bmc_wasm_protocol::system::{DateFormat, DateLayout, TimeFormat};
use bmc_wasm_protocol::time::{CalendarDate, LocalDateTime};
use bmc_wasm_runtime::{
    RuntimeConfig, RuntimeDisplayInfo, SystemSettings, SystemSnapshot, WasmWidgetRuntime,
};

const SHAPES: [DateShape; 10] = [
    DateShape::Numeric,
    DateShape::NumericDayMonth,
    DateShape::DayMonth,
    DateShape::DayMonthYear,
    DateShape::WeekdayDayMonth,
    DateShape::WeekdayDayMonthYear,
    DateShape::MonthYear,
    DateShape::Weekday,
    DateShape::Month,
    DateShape::Year,
];

const WIDTHS: [NameWidth; 2] = [NameWidth::Abbreviated, NameWidth::Full];

/// Where each import writes, and how much room it is given.
const OUT: usize = 0;
const OUT_LEN: usize = 256;

/// Where the first case's expected bytes sit;
/// each case gets [`OUT_LEN`] of its own.
const EXPECTED: usize = 1024;

/// One import call and what the core answers for it,
/// `None` where the import answers -1.
struct Case {
    what: String,
    call: String,
    expected: Option<Vec<u8>>,
}

fn day(year: u16, month: u8, day: u8) -> CalendarDate {
    CalendarDate::new(year, month, day).expect("BUG: a calendar date")
}

fn date_call(date: CalendarDate, shape: u32, width: u32) -> String {
    format!(
        "(call $date (i32.const {}) (i32.const {}) (i32.const {}) (i32.const {shape}) \
         (i32.const {width}) (i32.const {OUT}) (i32.const {OUT_LEN}))",
        date.year, date.month, date.day
    )
}

fn cases(settings: &SystemSettings) -> Vec<Case> {
    let intl = bmc_intl::shared_formatter(settings.language);
    let layout = settings.date_format.into();
    let tuesday = day(2025, 3, 4);
    let thursday = day(2025, 3, 6);

    let mut cases = Vec::new();
    for shape in SHAPES {
        for width in WIDTHS {
            cases.push(Case {
                what: format!("{shape:?} {width:?}"),
                call: date_call(tuesday, shape as u32, width as u32),
                expected: write_date(&intl, layout, tuesday, shape, width).map(String::into_bytes),
            });
        }
    }
    cases.push(Case {
        what: "a shape the host does not know".to_owned(),
        call: date_call(tuesday, 99, NameWidth::Abbreviated as u32),
        expected: None,
    });
    cases.push(Case {
        what: "a day the calendar does not hold".to_owned(),
        call: format!(
            "(call $date (i32.const 2025) (i32.const 2) (i32.const 29) (i32.const 0) \
             (i32.const 0) (i32.const {OUT}) (i32.const {OUT_LEN}))"
        ),
        expected: None,
    });
    cases.push(Case {
        what: "a range".to_owned(),
        call: format!(
            "(call $range (i32.const 2025) (i32.const 3) (i32.const 4) \
             (i32.const 2025) (i32.const 3) (i32.const 6) (i32.const {}) (i32.const {}) \
             (i32.const {OUT}) (i32.const {OUT_LEN}))",
            DateShape::DayMonth as u32,
            NameWidth::Abbreviated as u32,
        ),
        expected: write_date_range(
            &intl,
            layout,
            tuesday,
            thursday,
            DateShape::DayMonth,
            NameWidth::Abbreviated,
        )
        .map(String::into_bytes),
    });
    let time_call = |(hour, minute, second): (u8, u8, u8), precision: u32| {
        format!(
            "(call $time (i32.const {hour}) (i32.const {minute}) (i32.const {second}) \
             (i32.const {precision}) (i32.const {OUT}) (i32.const {OUT_LEN}))"
        )
    };
    for (hour, minute, second) in [(21, 41, 30), (9, 5, 7)] {
        for precision in [
            TimePrecision::Hour,
            TimePrecision::Minute,
            TimePrecision::Second,
        ] {
            cases.push(Case {
                what: format!("{hour}:{minute:02}:{second:02} to the {precision:?}"),
                call: time_call((hour, minute, second), precision as u32),
                expected: write_time_parts(
                    &intl,
                    hour,
                    minute,
                    second,
                    settings.time_format,
                    precision,
                )
                .and_then(|parts| encode_time_parts(&parts)),
            });
        }
    }
    cases.push(Case {
        what: "a precision the host does not know".to_owned(),
        call: time_call((21, 41, 30), 99),
        expected: None,
    });
    cases.extend(date_time_cases(settings));
    cases
}

fn date_time_call(hour: u8, shape: u32, width: u32, precision: u32) -> String {
    format!(
        "(call $date_time (i32.const 2025) (i32.const 3) (i32.const 4) \
         (i32.const {hour}) (i32.const 41) (i32.const 30) (i32.const {shape}) \
         (i32.const {width}) (i32.const {precision}) (i32.const {OUT}) (i32.const {OUT_LEN}))"
    )
}

/// Tuesday the 4th of March 2025 at 21:41:30, as [`date_time_call`] names it.
fn date_time_cases(settings: &SystemSettings) -> Vec<Case> {
    let intl = bmc_intl::shared_formatter(settings.language);
    let layout = settings.date_format.into();
    let tuesday = day(2025, 3, 4);
    let evening = LocalDateTime {
        year: tuesday.year,
        month: tuesday.month,
        day: tuesday.day,
        hour: 21,
        minute: 41,
        second: 30,
        weekday: tuesday.weekday,
    };
    let mut cases = Vec::new();
    for shape in SHAPES {
        for width in WIDTHS {
            cases.push(Case {
                what: format!("{shape:?} {width:?} with the time"),
                call: date_time_call(21, shape as u32, width as u32, TimePrecision::Minute as u32),
                expected: write_date_time(
                    &intl,
                    layout,
                    evening,
                    settings.time_format,
                    shape,
                    width,
                    TimePrecision::Minute,
                )
                .map(String::into_bytes),
            });
        }
    }
    cases.push(Case {
        what: "a date with an hour the clock does not show".to_owned(),
        call: date_time_call(24, 0, 0, TimePrecision::Minute as u32),
        expected: None,
    });
    cases.push(Case {
        what: "a date and a time to a precision the host does not know".to_owned(),
        call: date_time_call(21, 0, 0, 99),
        expected: None,
    });
    cases
}

/// A widget with one export per case,
/// answering 1 where the import's answer is the core's.
fn probe_wat(cases: &[Case]) -> String {
    let mut wat = format!(
        r#"
    (module
      (import "env" "host_format_date_by_shape"
        (func $date (param i32 i32 i32 i32 i32 i32 i32) (result i32)))
      (import "env" "host_format_date_range"
        (func $range (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))
      (import "env" "host_format_time_parts"
        (func $time (param i32 i32 i32 i32 i32 i32) (result i32)))
      (import "env" "host_format_date_time"
        (func $date_time (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))

      (memory (export "memory") 1)

      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})

      (func (export "render") (param i32))

      (func $same (param $a i32) (param $b i32) (param $len i32) (result i32)
        (block $differ
          (loop $next
            (if (i32.eqz (local.get $len)) (then (return (i32.const 1))))
            (br_if $differ
              (i32.ne (i32.load8_u (local.get $a)) (i32.load8_u (local.get $b))))
            (local.set $a (i32.add (local.get $a) (i32.const 1)))
            (local.set $b (i32.add (local.get $b) (i32.const 1)))
            (local.set $len (i32.sub (local.get $len) (i32.const 1)))
            (br $next)))
        i32.const 0)
    "#,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
    );
    for (index, case) in cases.iter().enumerate() {
        let check = match &case.expected {
            Some(bytes) => {
                let at = EXPECTED + index * OUT_LEN;
                let mut escaped = String::new();
                for byte in bytes {
                    write!(escaped, "\\{byte:02x}").expect("BUG: writing to a String");
                }
                writeln!(wat, r#"      (data (i32.const {at}) "{escaped}")"#)
                    .expect("BUG: writing to a String");
                format!(
                    "(if (result i32) (i32.eq (local.get $len) (i32.const {len})) \
                     (then (call $same (i32.const {OUT}) (i32.const {at}) (i32.const {len}))) \
                     (else (i32.const 0)))",
                    len = bytes.len()
                )
            }
            None => "(i32.eq (local.get $len) (i32.const -1))".to_owned(),
        };
        writeln!(
            wat,
            "      (func (export \"case_{index}\") (result i32) (local $len i32) \
             (local.set $len {call}) {check})",
            call = case.call
        )
        .expect("BUG: writing to a String");
    }
    wat.push_str("    )\n");
    wat
}

fn probe_runtime(wat: &str, settings: &SystemSettings) -> WasmWidgetRuntime {
    let wasm = wat::parse_str(wat).expect("BUG: probe WAT must parse");
    WasmWidgetRuntime::new(
        &wasm,
        480,
        480,
        ViewportShape::Rectangular,
        RuntimeDisplayInfo {
            width: 480,
            height: 480,
            shape: DisplayShape::Rectangular,
            dpi: 220,
        },
        chrono::Local::now().fixed_offset(),
        RuntimeConfig {
            system: SystemSnapshot {
                settings: settings.clone(),
                ..SystemSnapshot::default()
            },
            ..RuntimeConfig::default()
        },
    )
    .expect("BUG: a widget importing the date-by-shape imports must instantiate")
}

fn assert_imports_answer_as_the_core(settings: &SystemSettings) {
    let cases = cases(settings);
    let mut runtime = probe_runtime(&probe_wat(&cases), settings);

    for (index, case) in cases.iter().enumerate() {
        assert_eq!(
            runtime.call_export_i32(&format!("case_{index}")),
            Some(1),
            "{settings:?}: {}",
            case.what
        );
    }
}

#[test]
fn a_buffer_too_short_gets_what_fits_and_the_length_to_ask_for() {
    let wat = format!(
        r#"
    (module
      (import "env" "host_format_date_by_shape"
        (func $date (param i32 i32 i32 i32 i32 i32 i32) (result i32)))
      (memory (export "memory") 1)
      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})
      (func (export "render") (param i32))
      (func (export "short") (result i32)
        (call $date (i32.const 2025) (i32.const 3) (i32.const 4)
          (i32.const {shape}) (i32.const {width}) (i32.const 0) (i32.const 4)))
      (func (export "written") (result i32) (i32.load (i32.const 0)))
      (func (export "after") (result i32) (i32.load8_u (i32.const 4))))
    "#,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
        shape = DateShape::WeekdayDayMonthYear as u32,
        width = NameWidth::Full as u32,
    );
    let settings = SystemSettings {
        date_format: DateLayout::Fixed(DateFormat::DdMmYyyyDot),
        language: Language::EN_GB,
        ..SystemSettings::default()
    };
    let mut runtime = probe_runtime(&wat, &settings);

    let full = "Tuesday 4 March 2025";
    assert_eq!(
        runtime.call_export_i32("short"),
        Some(i32::try_from(full.len()).expect("BUG: a short date fits i32"))
    );
    assert_eq!(
        runtime.call_export_i32("written"),
        Some(i32::from_le_bytes(*b"Tues"))
    );
    assert_eq!(
        runtime.call_export_i32("after"),
        Some(0),
        "nothing past the room given"
    );
}

#[test]
fn a_widget_reads_through_the_imports_what_the_core_writes() {
    let profile =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/intl/profile-languages");
    Translations::install(Translations::load(&[profile]).0);

    for (language, date_format, time_format) in [
        (
            Language::EN_GB,
            DateLayout::Fixed(DateFormat::DdMmYyyyDot),
            TimeFormat::Hour24,
        ),
        (
            Language::EN_US,
            DateLayout::Fixed(DateFormat::MDYyyySlash),
            TimeFormat::Hour12,
        ),
        (
            Language::EN_GB,
            DateLayout::FollowLanguage,
            TimeFormat::Hour24,
        ),
        (Language::ZH, DateLayout::FollowLanguage, TimeFormat::Hour12),
    ] {
        assert_imports_answer_as_the_core(&SystemSettings {
            date_format,
            time_format,
            language,
            ..SystemSettings::default()
        });
    }
}
