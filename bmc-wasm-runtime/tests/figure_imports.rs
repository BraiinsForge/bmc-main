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

//! The figure and unit-list imports against the shared core,
//! and the per-kind imports beside them.

use core::fmt::Write;
use core::num::NonZeroUsize;

use bmc_intl::{Language, Translations};
use bmc_shared_utils::temperature::TemperatureUnit;
use bmc_shared_utils::unit_system::{MetricSpeedUnit, UnitSystem};
use bmc_ui::{DisplayShape, ViewportShape};
use bmc_wasm_protocol::figure::{
    Amount, CldrUnit, Digits, FIGURE_REQUEST_MAX_LEN, Figure, Measure, Part, Prefix, Sign, Style,
    UNIT_LIST_MAX_LEN, Unit, UnitList, Width, encode_affixed, encode_figure, encode_list_text,
    encode_unit_list,
};
use bmc_wasm_protocol::system::{NumberFormat, NumberStyle};
use bmc_wasm_runtime::{
    RuntimeConfig, RuntimeDisplayInfo, SystemSettings, SystemSnapshot, WasmWidgetRuntime,
};

const OUT: usize = 0;
/// The room every case gives its figure,
/// its answer and what it expects.
const ROOM: usize = 512;
const FIGURES: usize = 4 * 1_024;
const EXPECTED: usize = 32 * 1_024;
/// The cases the probe's one page of memory
/// holds between `FIGURES` and `EXPECTED`.
const MOST_CASES: usize = (EXPECTED - FIGURES).div_euclid(ROOM);

/// One call of an import, and the bytes it must leave
/// at `OUT`, or `None` for a refusal.
struct Case {
    what: String,
    /// The bytes laid at the case's own room,
    /// for a call that points at them.
    figure: Vec<u8>,
    /// The call, given where the case's room starts.
    call: Box<dyn Fn(usize) -> String>,
    expected: Option<Vec<u8>>,
}

fn styled(amount: Amount, unit: Unit, digits: Digits) -> Figure {
    Figure {
        amount,
        unit,
        style: Style {
            digits,
            ..Style::default()
        },
    }
}

fn figures() -> Vec<(&'static str, Figure)> {
    let terahash = || Part::own("H", CldrUnit::DigitalBit).prefixed(Prefix::Decimal(12));
    let celsius = || Unit::Measure(Part::cldr(CldrUnit::TemperatureCelsius).into());
    vec![
        (
            "a bare number",
            styled(
                Amount::Value(1_234_567.891),
                Unit::None,
                Digits::Decimals(2),
            ),
        ),
        (
            "a sign always shown",
            Figure {
                style: Style {
                    sign: Sign::Always,
                    ..Style::default()
                },
                ..styled(Amount::Value(5.5), celsius(), Digits::Decimals(0))
            },
        ),
        (
            "a range",
            styled(
                Amount::Range {
                    start: -1.5,
                    end: 2.5,
                },
                celsius(),
                Digits::Decimals(1),
            ),
        ),
        (
            "a measure of several parts",
            styled(
                Amount::Value(1_234.5),
                Unit::Measure(Measure::from(terahash()).per(Part::cldr(CldrUnit::DurationSecond))),
                Digits::Significant(NonZeroUsize::new(3).expect("BUG: three is not zero")),
            ),
        ),
        (
            "a currency",
            styled(
                Amount::Value(0.0456),
                Unit::Currency {
                    symbol: "$".to_owned(),
                },
                Digits::Decimals(4),
            ),
        ),
        (
            "a narrow unit",
            Figure {
                style: Style {
                    width: Width::Narrow,
                    ..Style::default()
                },
                ..styled(
                    Amount::Value(12.0),
                    Unit::Measure(Part::cldr(CldrUnit::LengthKilometer).into()),
                    Digits::Decimals(0),
                )
            },
        ),
        (
            "a prefix no language names",
            styled(
                Amount::Value(1.0),
                Unit::Measure(
                    Part::cldr(CldrUnit::PowerWatt)
                        .prefixed(Prefix::Decimal(4))
                        .into(),
                ),
                Digits::Decimals(0),
            ),
        ),
        (
            "an amount that is not a number",
            styled(Amount::Value(f64::NAN), Unit::None, Digits::Decimals(0)),
        ),
        (TOO_LONG_TO_ANSWER, too_long_to_answer()),
    ]
}

const TOO_LONG_TO_ANSWER: &str = "a unit longer than an answer carries";

/// An own unit of 255 bytes, which its prefix takes one byte past an answer.
/// A unit of one part is written whole, so the answer is what refuses it.
fn too_long_to_answer() -> Figure {
    let kilo_own = Part::own("x".repeat(255), CldrUnit::DigitalBit).prefixed(Prefix::Decimal(3));
    styled(
        Amount::Value(1.0),
        Unit::Measure(kilo_own.into()),
        Digits::Decimals(0),
    )
}

fn figure_call(len: usize) -> Box<dyn Fn(usize) -> String> {
    Box::new(move |at| {
        format!(
            "(call $figure (i32.const {at}) (i32.const {len}) (i32.const {OUT}) (i32.const {ROOM}))"
        )
    })
}

fn figure_cases(settings: &SystemSettings) -> Vec<Case> {
    let intl = bmc_intl::shared_formatter(settings.language);
    let numbers = settings.number_format.into();

    let mut cases: Vec<Case> = figures()
        .into_iter()
        .map(|(what, figure)| {
            let bytes = encode_figure(&figure).expect("BUG: the sample fits its lengths");
            Case {
                what: what.to_owned(),
                call: figure_call(bytes.len()),
                expected: intl
                    .figure(&figure, numbers)
                    .and_then(|affixed| encode_affixed(&affixed)),
                figure: bytes,
            }
        })
        .collect();
    cases.push(Case {
        what: "bytes that are no figure".to_owned(),
        figure: vec![0xff],
        call: figure_call(1),
        expected: None,
    });
    cases.push(Case {
        what: "a figure cut short".to_owned(),
        figure: vec![0],
        call: figure_call(1),
        expected: None,
    });
    cases.push(Case {
        what: "a figure past the end of memory".to_owned(),
        figure: Vec::new(),
        call: Box::new(|_| {
            format!(
                "(call $figure (i32.const 65530) (i32.const 64) (i32.const {OUT}) (i32.const {ROOM}))"
            )
        }),
        expected: None,
    });
    cases
}

/// Reads the list at `at`, or in the case's own room where there is none.
fn unit_list_call(at: Option<usize>, len: usize) -> Box<dyn Fn(usize) -> String> {
    Box::new(move |room| {
        format!(
            "(call $unit_list (i32.const {at}) (i32.const {len}) (i32.const {OUT}) (i32.const {ROOM}))",
            at = at.unwrap_or(room)
        )
    })
}

/// Three units, and the text `language` joins them with.
fn unit_list_case(language: Language) -> Case {
    let units = UnitList(["2天", "3小时", "57分钟"].map(str::to_owned).into());
    let figure = encode_unit_list(&units).expect("BUG: three short units fit");
    Case {
        what: format!("units to join in {language}"),
        call: unit_list_call(None, figure.len()),
        expected: encode_list_text(&bmc_intl::shared_formatter(language).unit_list(&units.0)),
        figure,
    }
}

fn refused_unit_list_cases() -> Vec<Case> {
    vec![
        Case {
            what: "a list cut short".to_owned(),
            figure: vec![1, 0xff],
            call: unit_list_call(None, 2),
            expected: None,
        },
        Case {
            what: "a list past the end of memory".to_owned(),
            figure: Vec::new(),
            call: unit_list_call(Some(65_530), 64),
            expected: None,
        },
    ]
}

/// The per-kind imports, which write by the snapshot's fixed format,
/// or under Follow by the one nearest the language.
fn per_kind_cases(settings: &SystemSettings) -> Vec<Case> {
    let fixed = settings
        .fixed_number_format(&bmc_intl::shared_formatter(settings.language))
        .into();
    let units = UnitSystem::from(settings.unit_system);
    let text = |what: &str, call: String, expected: String| Case {
        what: what.to_owned(),
        figure: Vec::new(),
        call: Box::new(move |_| call.clone()),
        expected: Some(expected.into_bytes()),
    };
    vec![
        text(
            "a number",
            format!(
                "(call $number (f64.const 1234567.891) (i32.const 2) (i32.const {OUT}) (i32.const {ROOM}))"
            ),
            bmc_shared_utils::number_format::NumberFormat::format_number(fixed, 1_234_567.891, 2),
        ),
        text(
            "a speed",
            format!(
                "(call $speed (f64.const 1234.5) (i32.const 1) (i32.const 0) (i32.const {OUT}) (i32.const {ROOM}))"
            ),
            units.format_speed(fixed, 1_234.5, 1, MetricSpeedUnit::KmH),
        ),
        text(
            "a distance",
            format!(
                "(call $distance (f64.const 1234.5) (i32.const 1) (i32.const {OUT}) (i32.const {ROOM}))"
            ),
            units.format_distance(fixed, 1_234.5, 1),
        ),
        text(
            "a temperature",
            format!(
                "(call $temperature (f64.const 1234.5) (i32.const 1) (i32.const 1) (i32.const {OUT}) (i32.const {ROOM}))"
            ),
            TemperatureUnit::from(settings.temperature_unit).format(fixed, 1_234.5, 1, true),
        ),
    ]
}

fn data(wat: &mut String, at: usize, bytes: &[u8]) {
    assert!(
        bytes.len() <= ROOM,
        "BUG: {} bytes in a case's room",
        bytes.len()
    );
    if bytes.is_empty() {
        return;
    }
    let mut escaped = String::new();
    for byte in bytes {
        write!(escaped, "\\{byte:02x}").expect("BUG: writing to a String");
    }
    writeln!(wat, r#"      (data (i32.const {at}) "{escaped}")"#)
        .expect("BUG: writing to a String");
}

/// A widget with one export per case, answering 1
/// where the import left what the case expects.
fn probe_wat(cases: &[Case]) -> String {
    assert!(cases.len() <= MOST_CASES, "BUG: {} cases", cases.len());
    let mut wat = format!(
        r#"
    (module
      (import "env" "host_format_figure"
        (func $figure (param i32 i32 i32 i32) (result i32)))
      (import "env" "host_format_unit_list"
        (func $unit_list (param i32 i32 i32 i32) (result i32)))
      (import "env" "host_format_number"
        (func $number (param f64 i32 i32 i32) (result i32)))
      (import "env" "host_format_speed"
        (func $speed (param f64 i32 i32 i32 i32) (result i32)))
      (import "env" "host_format_distance"
        (func $distance (param f64 i32 i32 i32) (result i32)))
      (import "env" "host_format_temperature"
        (func $temperature (param f64 i32 i32 i32 i32) (result i32)))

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
        let figure_at = FIGURES + index * ROOM;
        data(&mut wat, figure_at, &case.figure);
        let check = match &case.expected {
            Some(bytes) => {
                let at = EXPECTED + index * ROOM;
                data(&mut wat, at, bytes);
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
            call = (case.call)(figure_at)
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
    .expect("BUG: a widget importing the figure imports must instantiate")
}

fn assert_each_case_holds(cases: &[Case], settings: &SystemSettings) {
    let mut runtime = probe_runtime(&probe_wat(cases), settings);
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(
            runtime.call_export_i32(&format!("case_{index}")),
            Some(1),
            "{settings:?}: {}",
            case.what
        );
    }
}

fn install_the_profiles_languages() {
    let profile =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/intl/profile-languages");
    Translations::install(Translations::load(&[profile]).0);
}

fn settings(number_format: NumberStyle, language: Language) -> SystemSettings {
    SystemSettings {
        number_format,
        language,
        ..SystemSettings::default()
    }
}

fn fixed(format: NumberFormat) -> NumberStyle {
    NumberStyle::Fixed(format)
}

const FOLLOW: NumberStyle = NumberStyle::FollowLanguage;

#[test]
fn a_widget_reads_through_the_import_the_figure_the_core_writes() {
    install_the_profiles_languages();

    for (language, number_format) in [
        (Language::EN_GB, fixed(NumberFormat::SpaceGroupCommaDecimal)),
        (Language::EN_US, FOLLOW),
        (Language::ZH, fixed(NumberFormat::DotGroupCommaDecimal)),
        (Language::ZH, FOLLOW),
    ] {
        let settings = settings(number_format, language);
        let cases = figure_cases(&settings);
        let answered: Vec<&str> = cases
            .iter()
            .filter(|case| case.expected.is_some())
            .map(|case| case.what.as_str())
            .collect();
        assert_eq!(
            answered,
            [
                "a bare number",
                "a sign always shown",
                "a range",
                "a measure of several parts",
                "a currency",
                "a narrow unit",
            ],
            "{language}: the core answers these and refuses the rest"
        );
        assert_each_case_holds(&cases, &settings);
    }
}

/// The core's own answer read as text, as the comparison
/// with it proves no digits: the owner's fixed format,
/// or the language's own under Follow.
#[test]
fn the_number_style_decides_the_digits_the_cases_expect() {
    install_the_profiles_languages();
    let intl = bmc_intl::shared_formatter(Language::EN_GB);
    let (_, bare) = figures().remove(0);
    let written = |numbers: NumberStyle| {
        intl.figure(&bare, numbers.into())
            .expect("BUG: English writes a bare number")
            .to_string()
    };

    assert_eq!(
        written(fixed(NumberFormat::DotGroupCommaDecimal)),
        "1.234.567,89"
    );
    assert_eq!(written(FOLLOW), "1,234,567.89");
}

#[test]
fn a_widgets_units_are_joined_in_the_language_of_the_call() {
    install_the_profiles_languages();
    let settings = settings(fixed(NumberFormat::SpaceGroupCommaDecimal), Language::EN_GB);
    let cases = [Language::EN_GB, Language::ZH].map(unit_list_case);
    assert_ne!(
        cases[0].expected, cases[1].expected,
        "BUG: the two joins differ, or the calls below tell nothing apart"
    );
    let mut runtime = probe_runtime(&probe_wat(&cases), &settings);
    let matching = |runtime: &mut WasmWidgetRuntime| {
        [0, 1].map(|index| runtime.call_export_i32(&format!("case_{index}")))
    };

    assert_eq!(matching(&mut runtime), [Some(1), Some(0)]);

    runtime.deliver_system_update(SystemSnapshot {
        settings: SystemSettings {
            language: Language::ZH,
            ..settings
        },
        ..SystemSnapshot::default()
    });
    assert_eq!(
        matching(&mut runtime),
        [Some(0), Some(1)],
        "after the language changed"
    );
}

#[test]
fn what_is_no_unit_list_is_refused() {
    install_the_profiles_languages();
    let settings = settings(fixed(NumberFormat::SpaceGroupCommaDecimal), Language::EN_GB);
    assert_each_case_holds(&refused_unit_list_cases(), &settings);
}

#[test]
fn the_longest_unit_list_into_a_short_buffer_gets_the_length_to_ask_for() {
    install_the_profiles_languages();
    let settings = settings(fixed(NumberFormat::SpaceGroupCommaDecimal), Language::EN_GB);
    let longest = UnitList(vec!["x".repeat(255); 255]);
    let bytes = encode_unit_list(&longest).expect("BUG: the count and every length fit");
    assert_eq!(bytes.len(), UNIT_LIST_MAX_LEN);
    let answer =
        encode_list_text(&bmc_intl::shared_formatter(Language::EN_GB).unit_list(&longest.0))
            .expect("BUG: a space after each unit fits the layout");

    let list_at = 65_536;
    let mut escaped = String::new();
    for byte in &bytes {
        write!(escaped, "\\{byte:02x}").expect("BUG: writing to a String");
    }
    let wat = format!(
        r#"
    (module
      (import "env" "host_format_unit_list"
        (func $unit_list (param i32 i32 i32 i32) (result i32)))
      (memory (export "memory") 2)
      (data (i32.const {list_at}) "{escaped}")
      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})
      (func (export "render") (param i32))
      (func (export "short") (result i32)
        (call $unit_list (i32.const {list_at}) (i32.const {len}) (i32.const {OUT}) (i32.const 4)))
      (func (export "written") (result i32) (i32.load (i32.const {OUT})))
      (func (export "after") (result i32) (i32.load8_u (i32.const 4)))
    )
    "#,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
        len = bytes.len(),
    );
    let mut runtime = probe_runtime(&wat, &settings);

    assert_eq!(
        runtime.call_export_i32("short"),
        Some(i32::try_from(answer.len()).expect("BUG: the answer fits i32"))
    );
    let first = answer
        .first_chunk::<4>()
        .expect("BUG: the answer is longer than the room");
    assert_eq!(
        runtime.call_export_i32("written"),
        Some(i32::from_le_bytes(*first))
    );
    assert_eq!(
        runtime.call_export_i32("after"),
        Some(0),
        "nothing past the room given"
    );
}

#[test]
fn the_per_kind_imports_write_the_fixed_format_nearest_the_language_under_follow() {
    install_the_profiles_languages();
    let follow = settings(FOLLOW, Language::EN_GB);
    let cases = per_kind_cases(&follow);
    assert_eq!(
        cases[0].expected.as_deref(),
        Some(b"1,234,567.89".as_slice()),
        "the fixed format nearest British English"
    );

    assert_each_case_holds(&cases, &follow);
}

#[test]
fn the_per_kind_imports_write_by_a_fixed_format() {
    install_the_profiles_languages();
    let dotted = settings(fixed(NumberFormat::DotGroupCommaDecimal), Language::EN_GB);
    let cases = per_kind_cases(&dotted);
    assert_eq!(
        cases[0].expected.as_deref(),
        Some(b"1.234.567,89".as_slice()),
        "the owner's format, where English groups with commas"
    );

    assert_each_case_holds(&cases, &dotted);
}

/// Without this the case would pass on a core that refused the unit outright.
#[test]
fn the_core_writes_the_unit_too_long_to_answer() {
    install_the_profiles_languages();
    let written = bmc_intl::shared_formatter(Language::EN_GB)
        .figure(
            &too_long_to_answer(),
            fixed(NumberFormat::SpaceGroupCommaDecimal).into(),
        )
        .expect("BUG: English writes a prefixed own unit");

    let after = written
        .after
        .as_ref()
        .map_or(0, |after| after.text.as_str().len());
    assert!(after > usize::from(u8::MAX), "{written}");
    assert_eq!(encode_affixed(&written), None);
}

#[test]
fn a_figure_past_what_the_host_reads_is_refused_though_the_core_writes_it() {
    install_the_profiles_languages();
    let settings = settings(FOLLOW, Language::EN_GB);
    let long_id = || Part::own("a", CldrUnit::ConcentrMilligramOfglucosePerDeciliter);
    let divisors = (0..100).fold(
        Measure::from(Part::own("x", CldrUnit::DigitalBit)),
        |unit, _| unit.per(long_id()),
    );
    let figure = styled(
        Amount::Value(1.0),
        Unit::Measure(divisors),
        Digits::Decimals(0),
    );
    let bytes = encode_figure(&figure).expect("BUG: a hundred divisors fit the layout");
    assert!(
        bytes.len() > FIGURE_REQUEST_MAX_LEN,
        "BUG: {} bytes the host reads",
        bytes.len()
    );
    assert!(
        bmc_intl::shared_formatter(Language::EN_GB)
            .figure(&figure, FOLLOW.into())
            .and_then(|affixed| encode_affixed(&affixed))
            .is_some(),
        "BUG: the core writes the figure, or the refusal below says nothing of the cap"
    );

    let figure_at = 65_536;
    let mut escaped = String::new();
    for byte in &bytes {
        write!(escaped, "\\{byte:02x}").expect("BUG: writing to a String");
    }
    let wat = format!(
        r#"
    (module
      (import "env" "host_format_figure"
        (func $figure (param i32 i32 i32 i32) (result i32)))
      (memory (export "memory") 2)
      (data (i32.const {figure_at}) "{escaped}")
      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})
      (func (export "render") (param i32))
      (func (export "written") (result i32)
        (call $figure (i32.const {figure_at}) (i32.const {len}) (i32.const {OUT}) (i32.const {ROOM})))
    )
    "#,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
        len = bytes.len(),
    );
    let mut runtime = probe_runtime(&wat, &settings);

    assert_eq!(runtime.call_export_i32("written"), Some(-1));
}

#[test]
fn a_figure_is_written_by_the_settings_and_language_of_the_call() {
    install_the_profiles_languages();
    let (what, range) = figures().remove(2);
    assert_eq!(what, "a range");
    let figure = encode_figure(&range).expect("BUG: the sample fits its lengths");
    let dotted = settings(fixed(NumberFormat::DotGroupCommaDecimal), Language::EN_GB);
    let british = settings(FOLLOW, Language::EN_GB);
    let chinese = settings(FOLLOW, Language::ZH);
    let expected = |settings: &SystemSettings| {
        bmc_intl::shared_formatter(settings.language)
            .figure(&range, settings.number_format.into())
            .and_then(|affixed| encode_affixed(&affixed))
            .expect("BUG: every shipped language writes a range of degrees")
    };
    let answers = [expected(&dotted), expected(&british), expected(&chinese)];
    assert!(
        answers[0] != answers[1] && answers[1] != answers[2] && answers[0] != answers[2],
        "BUG: the three answers differ, or the calls below tell nothing apart"
    );
    let cases: Vec<Case> = answers
        .into_iter()
        .map(|answer| Case {
            what: String::new(),
            figure: figure.clone(),
            call: figure_call(figure.len()),
            expected: Some(answer),
        })
        .collect();
    let mut runtime = probe_runtime(&probe_wat(&cases), &dotted);
    let matching = |runtime: &mut WasmWidgetRuntime| {
        [0, 1, 2].map(|index| runtime.call_export_i32(&format!("case_{index}")))
    };

    assert_eq!(matching(&mut runtime), [Some(1), Some(0), Some(0)]);

    runtime.deliver_system_update(SystemSnapshot {
        settings: british,
        ..SystemSnapshot::default()
    });
    assert_eq!(
        matching(&mut runtime),
        [Some(0), Some(1), Some(0)],
        "after the settings changed"
    );

    runtime.deliver_system_update(SystemSnapshot {
        settings: chinese,
        ..SystemSnapshot::default()
    });
    assert_eq!(
        matching(&mut runtime),
        [Some(0), Some(0), Some(1)],
        "after the language changed"
    );
}

#[test]
fn a_buffer_too_short_gets_what_fits_and_the_length_to_ask_for() {
    install_the_profiles_languages();
    let settings = settings(FOLLOW, Language::EN_GB);
    let (_, bare) = figures().remove(0);
    let figure = encode_figure(&bare).expect("BUG: the sample fits its lengths");
    let answer = bmc_intl::shared_formatter(Language::EN_GB)
        .figure(&bare, FOLLOW.into())
        .and_then(|affixed| encode_affixed(&affixed))
        .expect("BUG: English writes a bare number");

    let mut wat = format!(
        r#"
    (module
      (import "env" "host_format_figure"
        (func $figure (param i32 i32 i32 i32) (result i32)))
      (memory (export "memory") 1)
      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})
      (func (export "render") (param i32))
      (func (export "short") (result i32)
        (call $figure (i32.const {FIGURES}) (i32.const {len}) (i32.const {OUT}) (i32.const 4)))
      (func (export "written") (result i32) (i32.load (i32.const {OUT})))
      (func (export "after") (result i32) (i32.load8_u (i32.const 4)))
    "#,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
        len = figure.len(),
    );
    data(&mut wat, FIGURES, &figure);
    wat.push_str("    )\n");
    let mut runtime = probe_runtime(&wat, &settings);

    assert_eq!(
        runtime.call_export_i32("short"),
        Some(i32::try_from(answer.len()).expect("BUG: a short answer fits i32"))
    );
    assert_eq!(
        runtime.call_export_i32("written"),
        Some(i32::from_le_bytes(
            *answer
                .first_chunk()
                .expect("BUG: the answer is longer than four bytes")
        ))
    );
    assert_eq!(
        runtime.call_export_i32("after"),
        Some(0),
        "nothing past the room given"
    );
}
