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

//! Dates and times of day as CLDR writes them in one language.
//! A caller asks for a shape and the language decides the order,
//! the names and the punctuation.
//! Under a fixed layout the caller decides the order of day and month,
//! and the language only names the parts and marks the day.

use std::array;
use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, LazyLock, OnceLock};

use bmc_intl_date::{DateShape, NameWidth, TimePart, TimePiece, TimePrecision};
use bmc_shared_time::time::{DateFormat, TimeSystem};
use bmc_shared_utils::typography::is_space_or_direction_mark;
use chrono::{Datelike, NaiveDate};
use icu_calendar::Gregorian;
use icu_datetime::fieldsets::enums::{CalendarPeriodFieldSet, DateFieldSet};
use icu_datetime::fieldsets::{E, ET, M, MD, MDE, T, Y, YM, YMD, YMDE};
use icu_datetime::input::{Date, DateTime, Time};
use icu_datetime::options::{Length, TimePrecision as IcuTimePrecision, YearStyle};
use icu_datetime::pattern::{
    DateTimePattern, FixedCalendarDateTimeNames, MonthNameLength, WeekdayNameLength,
};
use icu_datetime::preferences::HourCycle;
use icu_datetime::provider::fields::{self, Field, FieldSymbol};
use icu_datetime::provider::pattern::runtime::Pattern;
use icu_datetime::provider::pattern::{GenericPatternItem, PatternItem};
use icu_datetime::provider::range_patterns::DatetimePatternsRangeGlueV1;
use icu_datetime::provider::semantic_skeletons::marker_attrs::{
    PATTERN_LONG_DT, PATTERN_MEDIUM_DT, PATTERN_SHORT_DT,
};
use icu_datetime::provider::semantic_skeletons::{DatetimePatternsGlueV1, GluePattern};
use icu_datetime::range::FixedCalendarDateRangeFormatter;
use icu_datetime::{
    DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter, NoCalendarFormatter, parts,
};
use icu_locale_core::LanguageIdentifier;
use icu_locale_core::extensions::unicode::value;
use icu_locale_core::preferences::extensions::unicode::keywords::NumberingSystem;
use icu_provider::buf::AsDeserializingBufferProvider as _;
use icu_provider::{DataMarkerAttributes, DataPayload};
use strum::{EnumCount as _, IntoEnumIterator as _};
use writeable::{Part, PartsWrite, TryWriteable as _, Writeable};

use crate::Language;
use crate::data::Data;

fn icu_precision(precision: TimePrecision) -> IcuTimePrecision {
    match precision {
        TimePrecision::Hour => IcuTimePrecision::Hour,
        TimePrecision::Minute => IcuTimePrecision::Minute,
        TimePrecision::Second => IcuTimePrecision::Second,
    }
}

fn hour_cycle(system: TimeSystem) -> HourCycle {
    match system {
        TimeSystem::Hour12 => HourCycle::H12,
        TimeSystem::Hour24 => HourCycle::H23,
    }
}

fn is_numeric(shape: DateShape) -> bool {
    matches!(shape, DateShape::Numeric | DateShape::NumericDayMonth)
}

/// CLDR's lengths of the pattern joining a date and a time.
#[derive(Clone, Copy, strum_macros::EnumCount)]
enum GlueLength {
    Short,
    Medium,
    Long,
}

impl GlueLength {
    /// The glue a date of `shape` at `width` takes, as ICU4X picks it by the date's length:
    /// short beside a numeric date, medium beside abbreviated names, long beside full ones.
    fn of(shape: DateShape, width: NameWidth) -> Self {
        if is_numeric(shape) {
            return Self::Short;
        }
        match width {
            NameWidth::Abbreviated => Self::Medium,
            NameWidth::Full => Self::Long,
        }
    }

    const fn attributes(self) -> &'static DataMarkerAttributes {
        match self {
            Self::Short => PATTERN_SHORT_DT,
            Self::Medium => PATTERN_MEDIUM_DT,
            Self::Long => PATTERN_LONG_DT,
        }
    }
}

fn names_length(width: NameWidth) -> Length {
    match width {
        NameWidth::Abbreviated => Length::Medium,
        NameWidth::Full => Length::Long,
    }
}

/// The field set `shape` spells at `width`.
fn field_set(shape: DateShape, width: NameWidth) -> FieldSet {
    let length = names_length(width);
    match shape {
        DateShape::Numeric => FieldSet::Day(DateFieldSet::YMD(
            YMD::short().with_year_style(YearStyle::Full),
        )),
        DateShape::NumericDayMonth => FieldSet::Day(DateFieldSet::MD(MD::short())),
        DateShape::DayMonth => FieldSet::Day(DateFieldSet::MD(MD::for_length(length))),
        DateShape::DayMonthYear => FieldSet::Day(DateFieldSet::YMD(YMD::for_length(length))),
        DateShape::WeekdayDayMonth => FieldSet::Day(DateFieldSet::MDE(MDE::for_length(length))),
        DateShape::WeekdayDayMonthYear => {
            FieldSet::Day(DateFieldSet::YMDE(YMDE::for_length(length)))
        }
        DateShape::MonthYear => {
            FieldSet::Period(CalendarPeriodFieldSet::YM(YM::for_length(length)))
        }
        DateShape::Weekday => FieldSet::Day(DateFieldSet::E(E::for_length(length))),
        DateShape::Month => FieldSet::Period(CalendarPeriodFieldSet::M(M::for_length(length))),
        DateShape::Year => FieldSet::Period(CalendarPeriodFieldSet::Y(Y::for_length(length))),
    }
}

/// A date's field set: the two kinds take formatters of different types.
#[derive(Clone, Copy)]
enum FieldSet {
    Day(DateFieldSet),
    Period(CalendarPeriodFieldSet),
}

enum Single {
    Day(FixedCalendarDateTimeFormatter<Gregorian, DateFieldSet>),
    Period(FixedCalendarDateTimeFormatter<Gregorian, CalendarPeriodFieldSet>),
}

enum Ranged {
    Day(FixedCalendarDateRangeFormatter<Gregorian, DateFieldSet>),
    Period(FixedCalendarDateRangeFormatter<Gregorian, CalendarPeriodFieldSet>),
}

/// The ranges written. Where CLDR's range pattern writes a month or weekday
/// at another width than its single date, ICU4X 2.4 writes `M12` in its place
/// and panics in debug builds: https://github.com/unicode-org/icu4x/issues/8533.
/// These come out whole in en-GB, en-US and Chinese, and the others wait for the fix.
/// A language these fail in gets its two dates whole.
const RANGES: [(DateShape, NameWidth); 1] = [(DateShape::DayMonth, NameWidth::Abbreviated)];

/// Whether a range of `shape` at `width` is written at all.
pub(crate) fn range_written(shape: DateShape, width: NameWidth) -> bool {
    RANGES.contains(&(shape, width))
}

/// Where a fixed layout's date with names puts the month.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum_macros::EnumCount)]
pub enum NamesOrder {
    /// `4 Mar 2025`
    DayFirst,
    /// `Mar 4, 2025`
    MonthFirst,
}

/// A fixed layout's date with names: its CLDR pattern,
/// and the form of each name in it.
///
/// Beside a day a name takes CLDR's format form (`MMM`, `EEE`), otherwise
/// the stand-alone one (`LLL`, `ccc`), as CLDR's own month and year do:
/// Czech `24. prosince`, but `prosinec 2025`.
#[derive(Clone, Copy)]
pub(crate) struct Fixed {
    pattern: &'static str,
    month: Option<MonthNameLength>,
    weekday: Option<WeekdayNameLength>,
    cell: FixedCell,
}

impl Fixed {
    /// Whether the pattern writes a day,
    /// which takes the language's day mark.
    fn writes_day(self) -> bool {
        match self.cell {
            FixedCell::Day => true,
            FixedCell::Names(shape, ..) => writes_day(shape),
        }
    }
}

fn writes_day(shape: DateShape) -> bool {
    match shape {
        DateShape::Numeric
        | DateShape::NumericDayMonth
        | DateShape::DayMonth
        | DateShape::DayMonthYear
        | DateShape::WeekdayDayMonth
        | DateShape::WeekdayDayMonthYear => true,
        DateShape::MonthYear | DateShape::Weekday | DateShape::Month | DateShape::Year => false,
    }
}

/// Where a language keeps a fixed date once loaded.
#[derive(Clone, Copy)]
enum FixedCell {
    Day,
    Names(DateShape, NameWidth, NamesOrder),
}

/// A day on its own with the language's mark,
/// opening a range whose month the closing day names.
pub(crate) fn fixed_day() -> Fixed {
    Fixed {
        pattern: "d",
        month: None,
        weekday: None,
        cell: FixedCell::Day,
    }
}

/// The pattern a fixed layout writes `shape` with names in,
/// or `None` for a shape that writes no names.
pub(crate) fn fixed(shape: DateShape, width: NameWidth, order: NamesOrder) -> Option<Fixed> {
    use DateShape as S;
    use MonthNameLength::{
        Abbreviated as Mmm, StandaloneAbbreviated as Lll, StandaloneWide as Llll, Wide as Mmmm,
    };
    use NameWidth::{Abbreviated as A, Full as F};
    use NamesOrder::{DayFirst as D, MonthFirst as M};
    use WeekdayNameLength::{
        Abbreviated as Eee, StandaloneAbbreviated as Ccc, StandaloneWide as Cccc, Wide as Eeee,
    };

    #[rustfmt::skip]
    let (pattern, month, weekday) = match (shape, width, order) {
        (S::Numeric | S::NumericDayMonth | S::Year, _, _) => return None,
        (S::DayMonth,            A, D) => ("d MMM",              Some(Mmm),  None),
        (S::DayMonth,            F, D) => ("d MMMM",             Some(Mmmm), None),
        (S::DayMonth,            A, M) => ("MMM d",              Some(Mmm),  None),
        (S::DayMonth,            F, M) => ("MMMM d",             Some(Mmmm), None),
        (S::DayMonthYear,        A, D) => ("d MMM yyyy",         Some(Mmm),  None),
        (S::DayMonthYear,        F, D) => ("d MMMM yyyy",        Some(Mmmm), None),
        (S::DayMonthYear,        A, M) => ("MMM d, yyyy",        Some(Mmm),  None),
        (S::DayMonthYear,        F, M) => ("MMMM d, yyyy",       Some(Mmmm), None),
        (S::WeekdayDayMonth,     A, D) => ("EEE d MMM",          Some(Mmm),  Some(Eee)),
        (S::WeekdayDayMonth,     F, D) => ("EEEE d MMMM",        Some(Mmmm), Some(Eeee)),
        (S::WeekdayDayMonth,     A, M) => ("EEE, MMM d",         Some(Mmm),  Some(Eee)),
        (S::WeekdayDayMonth,     F, M) => ("EEEE, MMMM d",       Some(Mmmm), Some(Eeee)),
        (S::WeekdayDayMonthYear, A, D) => ("EEE d MMM yyyy",     Some(Mmm),  Some(Eee)),
        (S::WeekdayDayMonthYear, F, D) => ("EEEE d MMMM yyyy",   Some(Mmmm), Some(Eeee)),
        (S::WeekdayDayMonthYear, A, M) => ("EEE, MMM d, yyyy",   Some(Mmm),  Some(Eee)),
        (S::WeekdayDayMonthYear, F, M) => ("EEEE, MMMM d, yyyy", Some(Mmmm), Some(Eeee)),
        (S::MonthYear,           A, _) => ("LLL yyyy",           Some(Lll),  None),
        (S::MonthYear,           F, _) => ("LLLL yyyy",          Some(Llll), None),
        (S::Weekday,             A, _) => ("ccc",                None,       Some(Ccc)),
        (S::Weekday,             F, _) => ("cccc",               None,       Some(Cccc)),
        (S::Month,               A, _) => ("LLL",                Some(Lll),  None),
        (S::Month,               F, _) => ("LLLL",               Some(Llll), None),
    };
    // Without a day both orders write the same pattern, and share its names.
    let order = if writes_day(shape) { order } else { D };
    Some(Fixed {
        pattern,
        month,
        weekday,
        cell: FixedCell::Names(shape, width, order),
    })
}

/// A fixed layout's pattern with the names
/// it writes, loaded in one language.
struct Named {
    names: FixedCalendarDateTimeNames<Gregorian, DateFieldSet>,
    pattern: DateTimePattern,
}

/// The literal a pattern writes straight after its day,
/// before a space, a direction mark or the pattern's end: `.` in `d. MMMM`, `日` in `M月d日`.
/// One running into the next field is a separator, not a mark: `d-MMMM` has none.
fn mark_after_day(items: impl IntoIterator<Item = PatternItem>) -> String {
    let after_day = items
        .into_iter()
        .skip_while(|item| {
            !matches!(
                item,
                PatternItem::Field(Field {
                    symbol: FieldSymbol::Day(fields::Day::DayOfMonth),
                    ..
                })
            )
        })
        .skip(1);
    let mut mark = String::new();
    for item in after_day {
        match item {
            PatternItem::Literal(c) if is_space_or_direction_mark(c) => break,
            PatternItem::Literal(c) => mark.push(c),
            PatternItem::Field(_) => return String::new(),
        }
    }
    mark
}

/// `glue` with `first` for its placeholder 0 and `second` for its 1.
/// `None` for a glue with any other.
fn glued(glue: &GluePattern<'_>, first: &str, second: &str) -> Option<String> {
    let mut glued = String::new();
    for item in glue.pattern.items.iter() {
        match item {
            GenericPatternItem::Placeholder(0) => glued.push_str(first),
            GenericPatternItem::Placeholder(1) => glued.push_str(second),
            GenericPatternItem::Placeholder(_) => return None,
            GenericPatternItem::Literal(c) => glued.push(c),
        }
    }
    Some(glued)
}

/// A day and a month below ten and unlike each other,
/// so that the padding and the order both show.
const PROBE: NaiveDate =
    NaiveDate::from_ymd_opt(2025, 3, 4).expect("BUG: the probe is a calendar date");

/// Built from a language's data on first use,
/// `None` where its blob does not open into one.
type Lazy<T> = OnceLock<Option<T>>;

type ByShape<T> = [T; DateShape::COUNT];
type ByWidth<T> = [T; NameWidth::COUNT];
type ByOrder<T> = [T; NamesOrder::COUNT];
type ByClock<T> = [[T; TimePrecision::COUNT]; TimeSystem::COUNT];

/// One language's date and time formatters.
/// Data a blob lacks resolves to CLDR's root rather than failing,
/// which the check of the pack's markers keeps from happening.
pub(crate) struct DateTimeFormats {
    data: Arc<Data>,
    language: Language,
    single: ByShape<ByWidth<Lazy<Single>>>,
    /// In the order of [`RANGES`].
    ranged: [Lazy<Ranged>; RANGES.len()],
    range_glue: Lazy<DataPayload<DatetimePatternsRangeGlueV1>>,
    times: ByClock<Lazy<NoCalendarFormatter<T>>>,
    weekday_times: ByWidth<ByClock<Lazy<FixedCalendarDateTimeFormatter<Gregorian, ET>>>>,
    glues: [Lazy<DataPayload<DatetimePatternsGlueV1>>; GlueLength::COUNT],
    fixed: ByShape<ByWidth<ByOrder<Lazy<Named>>>>,
    fixed_day: Lazy<Named>,
}

fn empty_table<T, const COLUMNS: usize, const ROWS: usize>() -> [[OnceLock<T>; COLUMNS]; ROWS] {
    array::from_fn(|_| array::from_fn(|_| OnceLock::new()))
}

impl DateTimeFormats {
    pub(crate) fn new(data: Arc<Data>, language: Language) -> Self {
        Self {
            data,
            language,
            single: empty_table(),
            ranged: array::from_fn(|_| OnceLock::new()),
            range_glue: OnceLock::new(),
            times: empty_table(),
            weekday_times: array::from_fn(|_| empty_table()),
            glues: array::from_fn(|_| OnceLock::new()),
            fixed: array::from_fn(|_| empty_table()),
            fixed_day: OnceLock::new(),
        }
    }

    /// The base data's, which carries every shape the markers binary builds.
    pub(crate) fn english() -> Arc<Self> {
        static ENGLISH: LazyLock<Arc<DateTimeFormats>> =
            LazyLock::new(|| Arc::new(DateTimeFormats::new(Data::builtin(), Language::EN)));
        ENGLISH.clone()
    }

    pub(crate) fn date(
        &self,
        date: Date<Gregorian>,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        Some(match self.single(shape, width)? {
            Single::Day(formatter) => formatter.format(&date).to_string(),
            Single::Period(formatter) => formatter.format(&date).to_string(),
        })
    }

    /// `None` for a range not in [`RANGES`], as for one the data cannot build.
    pub(crate) fn date_range(
        &self,
        start: Date<Gregorian>,
        end: Date<Gregorian>,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        let (_, cell) = RANGES
            .iter()
            .zip(&self.ranged)
            .find(|(range, _)| **range == (shape, width))?;
        let ranged = cell
            .get_or_init(|| {
                let provider = self.data.fallback_provider();
                match field_set(shape, width) {
                    FieldSet::Day(fields) => self
                        .or_warn(
                            "date range",
                            FixedCalendarDateRangeFormatter::try_new_with_buffer_provider(
                                &provider,
                                self.preferences(),
                                fields,
                            ),
                        )
                        .map(Ranged::Day),
                    FieldSet::Period(fields) => self
                        .or_warn(
                            "date range",
                            FixedCalendarDateRangeFormatter::try_new_with_buffer_provider(
                                &provider,
                                self.preferences(),
                                fields,
                            ),
                        )
                        .map(Ranged::Period),
                }
            })
            .as_ref()?;
        let written = match ranged {
            Ranged::Day(formatter) => Unmarked::of(&formatter.format(&start, &end)),
            Ranged::Period(formatter) => Unmarked::of(&formatter.format(&start, &end)),
        };
        written.or_else(|| self.both_dates(start, end, shape, width))
    }

    /// `start` and `end` each written whole,
    /// joined as the language joins a range it has no pattern for.
    fn both_dates(
        &self,
        start: Date<Gregorian>,
        end: Date<Gregorian>,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        let glue = self
            .range_glue
            .get_or_init(|| {
                self.or_warn(
                    "date range glue",
                    self.data.load(self.language, DataMarkerAttributes::empty()),
                )
            })
            .as_ref()?;
        glued(
            glue.get(),
            &self.date(start, shape, width)?,
            &self.date(end, shape, width)?,
        )
    }

    /// `date` in `fixed`'s pattern with this language's names.
    /// `None` where the data holds no such names.
    pub(crate) fn fixed_date(&self, date: Date<Gregorian>, fixed: Fixed) -> Option<String> {
        let cell = match fixed.cell {
            FixedCell::Day => &self.fixed_day,
            FixedCell::Names(shape, width, order) => {
                &self.fixed[shape as usize][width as usize][order as usize]
            }
        };
        let named = cell.get_or_init(|| self.named(fixed)).as_ref()?;
        self.or_warn(
            "date names",
            named
                .names
                .with_pattern_unchecked(&named.pattern)
                .format(&date)
                .try_write_to_string()
                .map(Cow::into_owned)
                .map_err(|(error, _)| error),
        )
    }

    fn named(&self, fixed: Fixed) -> Option<Named> {
        let provider = self.data.fallback_provider();
        let provider = provider.as_deserializing();
        // A fixed layout keeps the digits it always wrote,
        // whatever the language counts in.
        let mut prefs = self.preferences();
        prefs.numbering_system = Some(NumberingSystem::try_from(value!("latn")).ok()?);
        let mut names = self.or_warn(
            "date names",
            FixedCalendarDateTimeNames::try_new_unstable(&provider, prefs),
        )?;
        if let Some(length) = fixed.month {
            self.or_warn("month names", names.load_month_names(&provider, length))?;
        }
        if let Some(length) = fixed.weekday {
            self.or_warn("weekday names", names.load_weekday_names(&provider, length))?;
        }
        let mark = if fixed.writes_day() {
            self.day_mark()
        } else {
            String::new()
        };
        let pattern = if mark.is_empty() {
            Cow::Borrowed(fixed.pattern)
        } else {
            let day = format!("d'{}'", mark.replace('\'', "''"));
            Cow::Owned(fixed.pattern.replacen('d', &day, 1))
        };
        let pattern = DateTimePattern::try_from_pattern_str(&pattern)
            .inspect_err(|error| {
                tracing::warn!(
                    language = %self.language,
                    %error,
                    %pattern,
                    "a fixed date pattern with this language's day mark does not parse",
                );
            })
            .ok()?;
        Some(Named { names, pattern })
    }

    /// The mark this language writes after a day beside a month's full name,
    /// read off its own pattern for one: Czech `d. MMMM` gives `.`.
    fn day_mark(&self) -> String {
        let (Some(probe), Some(Single::Day(formatter))) = (
            gregorian(PROBE),
            self.single(DateShape::DayMonth, NameWidth::Full),
        ) else {
            return String::new();
        };
        let pattern = Pattern::from(formatter.format(&probe).pattern());
        mark_after_day(pattern.items.iter())
    }

    /// The probe date written numerically, its parts marked.
    pub(crate) fn numeric_probe(&self) -> Option<Spans> {
        let probe = gregorian(PROBE)?;
        match self.single(DateShape::Numeric, NameWidth::Abbreviated)? {
            Single::Day(formatter) => Spans::of(&formatter.format(&probe)),
            Single::Period(formatter) => Spans::of(&formatter.format(&probe)),
        }
    }

    pub(crate) fn time_parts(
        &self,
        time: Time,
        system: TimeSystem,
        precision: TimePrecision,
    ) -> Option<Vec<TimePiece>> {
        let formatter = self.times[system as usize][precision as usize]
            .get_or_init(|| {
                let mut preferences = self.preferences();
                preferences.hour_cycle = Some(hour_cycle(system));
                self.or_warn(
                    "time",
                    NoCalendarFormatter::try_new_with_buffer_provider(
                        &self.data.fallback_provider(),
                        preferences,
                        T::for_length(Length::default())
                            .with_time_precision(icu_precision(precision)),
                    ),
                )
            })
            .as_ref()?;
        Spans::of(&formatter.format(&time))?.time_parts()
    }

    pub(crate) fn weekday_time(
        &self,
        date: Date<Gregorian>,
        time: Time,
        width: NameWidth,
        system: TimeSystem,
        precision: TimePrecision,
    ) -> Option<String> {
        let formatter = self.weekday_times[width as usize][system as usize][precision as usize]
            .get_or_init(|| {
                let mut preferences = self.preferences();
                preferences.hour_cycle = Some(hour_cycle(system));
                self.or_warn(
                    "weekday and time",
                    FixedCalendarDateTimeFormatter::try_new_with_buffer_provider(
                        &self.data.fallback_provider(),
                        preferences,
                        ET::for_length(names_length(width))
                            .with_time_precision(icu_precision(precision)),
                    ),
                )
            })
            .as_ref()?;
        Some(formatter.format(&DateTime { date, time }).to_string())
    }

    /// `date` and `time`, already written, joined
    /// by the glue a date of `shape` at `width` takes.
    ///
    /// `None` for a glue with a placeholder other
    /// than the date's and the time's.
    pub(crate) fn joined(
        &self,
        date: &str,
        time: &str,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        let length = GlueLength::of(shape, width);
        let glue = self.glues[length as usize]
            .get_or_init(|| {
                self.or_warn(
                    "date and time glue",
                    self.data.load(self.language, length.attributes()),
                )
            })
            .as_ref()?;
        glued(glue.get(), time, date)
    }

    fn single(&self, shape: DateShape, width: NameWidth) -> Option<&Single> {
        // A numeric shape spells no names, so every width shares its formatter.
        let width = if is_numeric(shape) {
            NameWidth::Abbreviated
        } else {
            width
        };
        self.single[shape as usize][width as usize]
            .get_or_init(|| {
                let provider = self.data.fallback_provider();
                match field_set(shape, width) {
                    FieldSet::Day(fields) => self
                        .or_warn(
                            "date",
                            FixedCalendarDateTimeFormatter::try_new_with_buffer_provider(
                                &provider,
                                self.preferences(),
                                fields,
                            ),
                        )
                        .map(Single::Day),
                    FieldSet::Period(fields) => self
                        .or_warn(
                            "date",
                            FixedCalendarDateTimeFormatter::try_new_with_buffer_provider(
                                &provider,
                                self.preferences(),
                                fields,
                            ),
                        )
                        .map(Single::Period),
                }
            })
            .as_ref()
    }

    fn preferences(&self) -> DateTimeFormatterPreferences {
        (&LanguageIdentifier::from(self.language)).into()
    }

    fn or_warn<Built, Error: fmt::Display>(
        &self,
        what: &str,
        built: Result<Built, Error>,
    ) -> Option<Built> {
        built
            .inspect_err(|error| {
                tracing::warn!(
                    language = %self.language,
                    %error,
                    "no {what} data for this language",
                );
            })
            .ok()
    }
}

/// `date` on the Gregorian calendar, or `None` past the years ICU4X's calendar holds: ±9999.
pub(crate) fn gregorian(date: NaiveDate) -> Option<Date<Gregorian>> {
    let month = u8::try_from(date.month()).ok()?;
    let day = u8::try_from(date.day()).ok()?;
    Date::try_new_gregorian(date.year(), month, day).ok()
}

/// The order a numeric date writes its fields in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    DayMonthYear,
    MonthDayYear,
    YearMonthDay,
}

/// A numeric date's look: its order, the separator between its fields,
/// and whether the day and the month are padded to two digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    order: Order,
    separator: char,
    padded_day: bool,
    padded_month: bool,
}

impl Layout {
    const fn of(format: DateFormat) -> Self {
        let (order, separator, padded) = match format {
            DateFormat::DdMmYyyyDot => (Order::DayMonthYear, '.', true),
            DateFormat::DdMmYyyySlash => (Order::DayMonthYear, '/', true),
            DateFormat::DMYyyySlash => (Order::DayMonthYear, '/', false),
            DateFormat::MDYyyySlash => (Order::MonthDayYear, '/', false),
            DateFormat::DdMmYyyyDash => (Order::DayMonthYear, '-', true),
            DateFormat::YyyyMDSlash => (Order::YearMonthDay, '/', false),
            DateFormat::YyyyMmDdDot => (Order::YearMonthDay, '.', true),
            DateFormat::YyyyMmDdDash => (Order::YearMonthDay, '-', true),
        };
        Self {
            order,
            separator,
            padded_day: padded,
            padded_month: padded,
        }
    }
}

/// The fixed layout nearest `layout`: the same order and separator, the padding as alike as can be.
/// `None` when no fixed layout has that order and separator.
pub(crate) fn nearest_fixed(layout: Layout) -> Option<DateFormat> {
    DateFormat::iter()
        .filter(|&fixed| {
            let fixed = Layout::of(fixed);
            fixed.order == layout.order && fixed.separator == layout.separator
        })
        .min_by_key(|&fixed| {
            let fixed = Layout::of(fixed);
            usize::from(fixed.padded_day != layout.padded_day)
                + usize::from(fixed.padded_month != layout.padded_month)
        })
}

/// Formatted text in which ICU4X marked no error.
///
/// It marks one around the placeholder it writes for a name it did not load.
/// Failing there also stops it short of its debug assertion on the same error.
#[derive(Default)]
struct Unmarked(String);

impl fmt::Write for Unmarked {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.push_str(s);
        Ok(())
    }
}

impl PartsWrite for Unmarked {
    type SubPartsWrite = Self;

    fn with_part(
        &mut self,
        part: Part,
        mut f: impl FnMut(&mut Self) -> fmt::Result,
    ) -> fmt::Result {
        if part == Part::ERROR {
            return Err(fmt::Error);
        }
        f(self)
    }
}

impl Unmarked {
    fn of(formatted: &impl Writeable) -> Option<String> {
        let mut text = Self::default();
        formatted.write_to_parts(&mut text).ok()?;
        Some(text.0)
    }
}

/// Formatted text and where each of its parts lies in it.
#[derive(Default)]
pub(crate) struct Spans {
    text: String,
    parts: Vec<(Part, Range<usize>)>,
}

impl fmt::Write for Spans {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.text.push_str(s);
        Ok(())
    }
}

impl PartsWrite for Spans {
    type SubPartsWrite = Self;

    fn with_part(
        &mut self,
        part: Part,
        mut f: impl FnMut(&mut Self) -> fmt::Result,
    ) -> fmt::Result {
        let start = self.text.len();
        f(self)?;
        self.parts.push((part, start..self.text.len()));
        Ok(())
    }
}

impl Spans {
    fn of(formatted: &impl Writeable) -> Option<Self> {
        let mut spans = Self::default();
        formatted.write_to_parts(&mut spans).ok()?;
        Some(spans)
    }

    fn text(&self, span: Range<usize>) -> Option<&str> {
        self.text.get(span)
    }

    fn span(&self, part: Part) -> Option<Range<usize>> {
        self.parts
            .iter()
            .filter(|(of, _)| *of == part)
            .map(|(_, span)| span.clone())
            .min_by_key(|span| span.start)
    }

    fn time_parts(&self) -> Option<Vec<TimePiece>> {
        let piece = |part, text: &str| TimePiece {
            part,
            text: text.to_owned(),
        };
        let mut known: Vec<(TimePart, Range<usize>)> = [
            (TimePart::Hour, parts::HOUR),
            (TimePart::Minute, parts::MINUTE),
            (TimePart::Second, parts::SECOND),
            (TimePart::DayPeriod, parts::DAY_PERIOD),
        ]
        .into_iter()
        .filter_map(|(kind, part)| Some((kind, self.span(part)?)))
        .collect();
        known.sort_by_key(|(_, span)| span.start);

        let mut pieces = Vec::new();
        let mut at = 0;
        let mut before = None;
        for (kind, span) in known {
            if at < span.start {
                let literal = match (before, kind) {
                    (Some(TimePart::Hour), TimePart::Minute)
                    | (Some(TimePart::Minute), TimePart::Second) => TimePart::Separator,
                    _ => TimePart::Gap,
                };
                pieces.push(piece(literal, self.text(at..span.start)?));
            }
            pieces.push(piece(kind, self.text(span.clone())?));
            at = span.end;
            before = Some(kind);
        }
        if at < self.text.len() {
            pieces.push(piece(TimePart::Gap, self.text(at..self.text.len())?));
        }
        Some(pieces)
    }

    /// A numeric date's layout, or `None` when its fields are not three apart by one separator.
    pub(crate) fn layout(&self) -> Option<Layout> {
        let (year, month, day) = (
            self.span(parts::YEAR)?,
            self.span(parts::MONTH)?,
            self.span(parts::DAY)?,
        );
        let (order, [first, second, third]) = if day.start < month.start && month.start < year.start
        {
            (Order::DayMonthYear, [&day, &month, &year])
        } else if month.start < day.start && day.start < year.start {
            (Order::MonthDayYear, [&month, &day, &year])
        } else if year.start < month.start && month.start < day.start {
            (Order::YearMonthDay, [&year, &month, &day])
        } else {
            return None;
        };
        let separator = |from: usize, to: usize| -> Option<char> {
            let mut chars = self
                .text(from..to)?
                .trim_matches(is_space_or_direction_mark)
                .chars();
            let separator = chars.next()?;
            chars.next().is_none().then_some(separator)
        };
        let separator_one = separator(first.end, second.start)?;
        let separator_two = separator(second.end, third.start)?;
        if separator_one != separator_two {
            return None;
        }
        let padded = |field| Some(self.text(field)?.chars().count() == 2);
        Some(Layout {
            order,
            separator: separator_one,
            padded_day: padded(day.clone())?,
            padded_month: padded(month.clone())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use bmc_shared_utils::typography::RLM;

    use super::*;

    /// A written date from its pieces, a field as its part and a literal as `None`.
    fn written(pieces: &[(Option<Part>, &str)]) -> Spans {
        let mut spans = Spans::default();
        for (part, text) in pieces {
            let start = spans.text.len();
            spans.text.push_str(text);
            if let Some(part) = part {
                spans.parts.push((*part, start..spans.text.len()));
            }
        }
        spans
    }

    fn day_month_year(first: &str, second: &str) -> Option<Layout> {
        written(&[
            (Some(parts::DAY), "4"),
            (None, first),
            (Some(parts::MONTH), "3"),
            (None, second),
            (Some(parts::YEAR), "2025"),
        ])
        .layout()
    }

    #[test]
    fn a_name_beside_a_day_takes_the_format_form_and_any_other_the_stand_alone_one() {
        use DateShape as S;
        use NameWidth::{Abbreviated as A, Full as F};

        let shapes = [
            S::Numeric,
            S::NumericDayMonth,
            S::DayMonth,
            S::DayMonthYear,
            S::WeekdayDayMonth,
            S::WeekdayDayMonthYear,
            S::MonthYear,
            S::Weekday,
            S::Month,
            S::Year,
        ];
        assert_eq!(shapes.len(), DateShape::COUNT, "every shape is checked");
        let longest_run = |pattern: &str, letter: char| {
            pattern
                .split(|c| c != letter)
                .map(str::len)
                .max()
                .unwrap_or_default()
        };
        for shape in shapes {
            for width in [A, F] {
                for order in [NamesOrder::DayFirst, NamesOrder::MonthFirst] {
                    let Some(fixed) = fixed(shape, width, order) else {
                        assert!(
                            matches!(shape, S::Numeric | S::NumericDayMonth | S::Year),
                            "{shape:?} writes names"
                        );
                        continue;
                    };
                    let pattern = fixed.pattern;
                    let context = format!("{shape:?} {width:?} {order:?}: {pattern}");
                    let (month, weekday, other_month, other_weekday) = if fixed.writes_day() {
                        ('M', 'E', 'L', 'c')
                    } else {
                        ('L', 'c', 'M', 'E')
                    };
                    let (month_length, weekday_length) = match (fixed.writes_day(), width) {
                        (true, A) => (MonthNameLength::Abbreviated, WeekdayNameLength::Abbreviated),
                        (true, F) => (MonthNameLength::Wide, WeekdayNameLength::Wide),
                        (false, A) => (
                            MonthNameLength::StandaloneAbbreviated,
                            WeekdayNameLength::StandaloneAbbreviated,
                        ),
                        (false, F) => (
                            MonthNameLength::StandaloneWide,
                            WeekdayNameLength::StandaloneWide,
                        ),
                    };
                    let run = if width == F { 4 } else { 3 };

                    assert_eq!(longest_run(pattern, other_month), 0, "{context}");
                    assert_eq!(longest_run(pattern, other_weekday), 0, "{context}");
                    let written = |letter| match longest_run(pattern, letter) {
                        0 => false,
                        written => {
                            assert_eq!(written, run, "{context}");
                            true
                        }
                    };
                    assert_eq!(
                        fixed.month,
                        written(month).then_some(month_length),
                        "{context}"
                    );
                    assert_eq!(
                        fixed.weekday,
                        written(weekday).then_some(weekday_length),
                        "{context}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_day_mark_is_what_follows_the_day_before_a_space_or_the_end() {
        for (language, pattern, mark) in [
            ("cs", "d. MMMM", "."),
            ("hu", "MMMM d.", "."),
            ("zh", "M月d日", "日"),
            ("ko", "MMMM d일", "일"),
            ("gd", "d'mh' MMMM", "mh"),
            ("cs with an RLM after its mark", "d.\u{200f} MMMM", "."),
            ("eu, losing the month's genitive", "MMMM'ren' d('a')", "(a)"),
            ("en-GB", "d MMMM", ""),
            ("en-US", "MMMM d", ""),
            ("ky", "d-MMMM", ""),
        ] {
            let pattern = DateTimePattern::try_from_pattern_str(pattern)
                .expect("BUG: a CLDR day and month pattern");
            assert_eq!(
                mark_after_day(Pattern::from(pattern).items.iter()),
                mark,
                "{language}"
            );
        }
    }

    #[test]
    fn a_separator_marked_for_direction_reads_as_the_separator() {
        let marked = format!("{RLM}/");
        assert_eq!(
            day_month_year(&marked, &marked),
            Some(day_first('/', false)),
            "Arabic's numeric date, an `RLM` before each slash"
        );
    }

    #[test]
    fn a_date_whose_separators_differ_has_no_layout() {
        assert_eq!(day_month_year("/", "-"), None);
    }

    #[test]
    fn a_separator_of_more_than_one_character_has_no_layout() {
        assert_eq!(day_month_year("//", "//"), None);
    }

    #[test]
    fn a_date_in_an_order_no_fixed_layout_uses_has_no_layout() {
        let year_day_month = written(&[
            (Some(parts::YEAR), "2025"),
            (None, "/"),
            (Some(parts::DAY), "4"),
            (None, "/"),
            (Some(parts::MONTH), "3"),
        ]);
        assert_eq!(year_day_month.layout(), None);
    }

    const fn day_first(separator: char, padded: bool) -> Layout {
        Layout {
            order: Order::DayMonthYear,
            separator,
            padded_day: padded,
            padded_month: padded,
        }
    }

    #[test]
    fn of_the_fixed_layouts_in_its_order_and_separator_the_padding_picks_one() {
        assert_eq!(
            nearest_fixed(day_first('/', false)),
            Some(DateFormat::DMYyyySlash)
        );
        assert_eq!(
            nearest_fixed(day_first('/', true)),
            Some(DateFormat::DdMmYyyySlash)
        );
    }

    #[test]
    fn a_layout_padded_unlike_any_fixed_one_takes_the_nearest() {
        assert_eq!(
            nearest_fixed(day_first('.', false)),
            Some(DateFormat::DdMmYyyyDot),
            "Czech's `4. 3. 2025` reads as `04.03.2025`"
        );
    }

    #[test]
    fn a_separator_no_fixed_layout_has_matches_none() {
        assert_eq!(nearest_fixed(day_first(',', true)), None);
    }
}
