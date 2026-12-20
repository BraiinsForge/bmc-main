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

//! The formatter every Rust surface words its copy through.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use bmc_intl_figure::{Affixed, Figure, ListText};
use bmc_shared_time::time::{DateFormat, DateLayout, TimeSystem};
use bmc_shared_utils::number_format::{NumberFormat, NumberStyle};
use bmc_shared_utils::typography::ENDASH;
use bmc_ui::TextTransform;
use chrono::{Datelike as _, NaiveDate, NaiveTime};
use formatjs_icu_messageformat::Locale;
use formatjs_intl::{IntlContext, MessageCatalog, MessageDescriptor, MessageDescriptorRef};
use icu_datetime::input::Time;

use crate::date::{self, DateTimeFormats, NamesOrder};
use crate::figures;
use crate::text_case;
use crate::time::{Direction, QuantityFormats, TimeUnit, TimeWidth};
use crate::{Clock, DateShape, NameWidth, Side, TimePiece, TimePrecision};
use crate::{DEFAULT_LOCALE, Language, Values};

/// A `formatjs_intl::Intl` for one device language.
///
/// The methods are those `format_message!` expands to, so the macro works on this as on the original.
pub struct Intl {
    language: Language,
    /// The language its dates and letter case follow: `language`,
    /// or English where no pack, its own or a parent's, words it.
    /// The built-in Englishes need none.
    written: Language,
    version: u64,
    inner: formatjs_intl::Intl,
    /// In the language of the pack its copy comes from:
    /// `zh` for a `zh-SG` without its own, and one English
    /// for `en-GB` and `en-US` alike.
    quantities: Arc<QuantityFormats>,
    /// In `written`, as `en-GB` and `en-US` order a date apart.
    date_times: Arc<DateTimeFormats>,
}

impl Intl {
    /// `language` resolved to the catalog it negotiates to.
    /// `context` holds the CLDR data and the parsed patterns.
    pub(crate) fn over(
        language: Language,
        written: Language,
        version: u64,
        catalog: Arc<MessageCatalog>,
        context: &IntlContext,
        quantities: Arc<QuantityFormats>,
        date_times: Arc<DateTimeFormats>,
    ) -> Result<Self, formatjs_intl::Error> {
        Ok(Self {
            language,
            written,
            version,
            inner: formatjs_intl::Intl::try_new_with_context(
                [language.tag()],
                DEFAULT_LOCALE,
                catalog,
                context,
            )?,
            quantities,
            date_times,
        })
    }

    /// `date` spelled as `shape` asks.
    /// `None` past the years ICU4X's calendar holds, ±9999,
    /// and where neither this language's data nor English's writes it.
    #[must_use]
    pub fn date(&self, date: NaiveDate, shape: DateShape, width: NameWidth) -> Option<String> {
        let date = date::gregorian(date)?;
        self.by_date_times(|date_times| date_times.date(date, shape, width))
    }

    /// `date` as a fixed layout writes `shape` with names:
    /// day and month in `order`, with the language's names and its mark on the day.
    ///
    /// `None` for a shape that writes no names, which a fixed layout spells on its own,
    /// past the years ICU4X's calendar holds, ±9999,
    /// and where neither this language's data nor English's writes it.
    #[must_use]
    pub fn fixed_date(
        &self,
        date: NaiveDate,
        shape: DateShape,
        width: NameWidth,
        order: NamesOrder,
    ) -> Option<String> {
        let fixed = date::fixed(shape, width, order)?;
        let date = date::gregorian(date)?;
        self.by_date_times(|date_times| date_times.fixed_date(date, fixed))
    }

    /// From `start` to `end` spelled as `shape` asks,
    /// as the language writes a range, naming once what the two share:
    ///  - `24 – 26 Dec`
    ///  - en-US `Dec 24 – 26`
    ///  - Chinese `12月24日至26日`
    ///
    /// Where ICU4X cannot write the language's own range,
    /// both dates stand whole: Finnish `24.12.–26.12.`
    ///
    /// Written as given, an `end` before `start` included.
    /// Across a year both dates stand whole, joined as the language joins any two:
    /// Chinese `12月24日 – 1月2日`.
    /// A shape without the year still names none, so dates a year apart read `24 Dec – 24 Dec`.
    ///
    /// `None` for a range this device does not write yet, so the caller composes its own,
    /// past the years ICU4X's calendar holds, ±9999,
    /// and where neither this language's data nor English's writes it.
    #[must_use]
    pub fn date_range(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        shape: DateShape,
        width: NameWidth,
    ) -> Option<String> {
        if !date::range_written(shape, width) {
            return None;
        }
        let (start, end) = (date::gregorian(start)?, date::gregorian(end)?);
        self.by_date_times(|date_times| date_times.date_range(start, end, shape, width))
    }

    /// From `start` to `end` as a fixed layout writes `shape`
    /// with names, joined by a spaced dash.
    ///
    /// Day first, a month the two share is named once,
    /// at the end: `21 – 23 Aug`, Chinese `21日 – 23日 8月`.
    ///
    /// Month first, or across a month or a year,
    /// each end is written whole: `Aug 21 – Aug 23`.
    /// A range of one day is that day.
    ///
    /// `None` for a range this device does not write yet,
    /// and past the years ICU4X's calendar holds: ±9999.
    #[must_use]
    pub fn fixed_date_range(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        shape: DateShape,
        width: NameWidth,
        order: NamesOrder,
    ) -> Option<String> {
        if !date::range_written(shape, width) {
            return None;
        }
        let closing = self.fixed_date(end, shape, width, order)?;
        if start == end {
            return Some(closing);
        }
        let shares_month = (start.year(), start.month()) == (end.year(), end.month());
        let opening =
            if shape == DateShape::DayMonth && order == NamesOrder::DayFirst && shares_month {
                let start = date::gregorian(start)?;
                self.by_date_times(|date_times| date_times.fixed_date(start, date::fixed_day()))?
            } else {
                self.fixed_date(start, shape, width, order)?
            };
        Some(format!("{opening} {ENDASH} {closing}"))
    }

    /// `time` to `precision` on the owner's clock,
    /// in pieces a caller can style apart.
    #[must_use]
    pub fn time_parts(
        &self,
        time: NaiveTime,
        system: TimeSystem,
        precision: TimePrecision,
    ) -> Vec<TimePiece> {
        let time = Time::from(time);
        self.by_date_times(|date_times| date_times.time_parts(time, system, precision))
            .unwrap_or_default()
    }

    /// [`Self::time_parts`] as one text: `9 PM`, `9:41:30 PM`, Chinese `下午9:41`.
    #[must_use]
    pub fn time(&self, time: NaiveTime, system: TimeSystem, precision: TimePrecision) -> String {
        self.time_parts(time, system, precision)
            .into_iter()
            .map(|piece| piece.text)
            .collect()
    }

    /// A date of `shape` at `width` and a time of day,
    /// both already written, joined as the language joins
    /// the two: `12/24/2025, 9:41 PM`, Chinese `2025/12/24 下午9:41`.
    #[must_use]
    pub fn join_date_time(
        &self,
        date: &str,
        time: &str,
        shape: DateShape,
        width: NameWidth,
    ) -> String {
        self.by_date_times(|date_times| date_times.joined(date, time, shape, width))
            .unwrap_or_default()
    }

    /// The weekday `date` falls on and `time` to `precision`
    /// on the owner's clock, in the language's own pattern
    /// for the two: `Wed, 9:41 PM`.
    ///
    /// `None` past the years ICU4X's calendar holds, ±9999,
    /// and where neither this language's data nor English's writes it.
    #[must_use]
    pub fn weekday_time(
        &self,
        date: NaiveDate,
        time: NaiveTime,
        width: NameWidth,
        system: TimeSystem,
        precision: TimePrecision,
    ) -> Option<String> {
        let date = date::gregorian(date)?;
        let time = Time::from(time);
        self.by_date_times(|date_times| {
            date_times.weekday_time(date, time, width, system, precision)
        })
    }

    /// [`Self::time_parts`] as digits and a day period,
    /// for a screen that draws them apart.
    #[must_use]
    pub fn clock(&self, time: NaiveTime, system: TimeSystem, precision: TimePrecision) -> Clock {
        Clock::from_pieces(&self.time_parts(time, system, precision))
    }

    /// The side of the digits this language writes a 12-hour day period on,
    /// for a screen given the two as separate texts.
    #[must_use]
    pub fn day_period_side(&self) -> Side {
        const EVENING: NaiveTime =
            NaiveTime::from_hms_opt(21, 41, 0).expect("BUG: 21:41 is a time of day");
        self.clock(EVENING, TimeSystem::Hour12, TimePrecision::Minute)
            .day_period
            .map_or(Side::After, |period| period.side)
    }

    /// The fixed date layout nearest this language's numeric date, for whoever reads only those.
    /// `None` when none has its order and separator.
    #[must_use]
    pub fn legacy_date_format(&self) -> Option<DateFormat> {
        date::nearest_fixed(
            self.by_date_times(DateTimeFormats::numeric_probe)?
                .layout()?,
        )
    }

    /// The fixed number format that groups and points a number as this language does,
    /// for whoever reads only those. `None` when none of them does.
    #[must_use]
    pub fn legacy_number_format(&self) -> Option<NumberFormat> {
        figures::nearest_fixed(&self.quantities)
    }

    /// `layout` for whoever reads only fixed layouts: under Follow,
    /// the one nearest this language, or the default where none is.
    #[must_use]
    pub fn fixed_date_format(&self, layout: DateLayout) -> DateFormat {
        match layout {
            DateLayout::Fixed(format) => format,
            DateLayout::FollowLanguage => self.legacy_date_format().unwrap_or_default(),
        }
    }

    /// `style` for whoever reads only fixed formats: under Follow,
    /// the one nearest this language, or the default where none is.
    #[must_use]
    pub fn fixed_number_format(&self, style: NumberStyle) -> NumberFormat {
        match style {
            NumberStyle::Fixed(format) => format,
            NumberStyle::FollowLanguage => self.legacy_number_format().unwrap_or_default(),
        }
    }

    /// By this language's date and time formatters,
    /// or English's where its blob does not open into one.
    fn by_date_times<T>(&self, spell: impl Fn(&DateTimeFormats) -> Option<T>) -> Option<T> {
        spell(&self.date_times).or_else(|| spell(&DateTimeFormats::english()))
    }

    /// `text` in `transform`'s letter case as the language of this copy writes it,
    /// borrowed where nothing changes and as written in a script without case.
    #[must_use]
    pub fn cased<'a>(&self, text: &'a str, transform: TextTransform) -> Cow<'a, str> {
        text_case::cased(text, transform, self.written)
    }

    /// `count` units behind or ahead of now: "5 hours ago", Czech "před 5 hodinami".
    #[must_use]
    pub fn relative_time(
        &self,
        count: u64,
        unit: TimeUnit,
        width: TimeWidth,
        direction: Direction,
    ) -> String {
        self.by_quantities(|quantities| quantities.relative(count, unit, width, direction))
            .unwrap_or_default()
    }

    /// The present moment, as relative times word it: "now", Chinese "现在".
    #[must_use]
    pub fn now(&self, width: TimeWidth) -> String {
        self.by_quantities(|quantities| quantities.now(width))
            .unwrap_or_default()
    }

    /// `count` of `unit` alone, abbreviated: "30s".
    /// Spelled out, a count can decline with the words around it, so that is left to whole messages.
    #[must_use]
    pub fn time_count(&self, count: u64, unit: TimeUnit) -> String {
        self.by_quantities(|quantities| quantities.count(count, unit))
            .unwrap_or_default()
    }

    /// `figure` as this language writes it, its digits and signs by `numbers`.
    /// English's unit and range patterns stand in for missing ones, its currency patterns do not.
    ///
    /// A unit of several parts is composed of exactly those, so one CLDR names whole,
    /// as `speed-kilometer-per-hour`, reads as CLDR has it only when asked for by that name.
    ///
    /// `None` for:
    ///  - a value that is not finite
    ///  - a unit, or the unit an own one is like, that CLDR does not name
    ///  - a prefix CLDR has no pattern for
    ///  - a unit of several parts whose text runs past 255 bytes
    ///  - a currency the language has no usable pattern for, or a signed one across a range
    ///  - digits or a sign the language's data cannot write when following it
    #[must_use]
    pub fn figure(&self, figure: &Figure, numbers: NumberStyle) -> Option<Affixed> {
        let written = figures::write(
            &self.quantities,
            &QuantityFormats::english(),
            figure,
            numbers,
        );
        if written.is_none() {
            tracing::debug!(language = %self.language, ?figure, "a figure not written");
        }
        written
    }

    /// What this language writes around the parts of one value,
    /// each a figure already written, joining them as narrowly
    /// as it joins units:
    ///  - the spaces of `2d 3h 57m`
    ///  - nothing in Chinese `2天3小时57分钟`
    ///  - `, ` and ` eta ` in Basque `2 e., 3 h eta 57 min`
    #[must_use]
    pub fn unit_list(&self, parts: &[impl AsRef<str>]) -> ListText {
        self.by_quantities(|quantities| figures::unit_list(quantities, parts))
            .unwrap_or_default()
    }

    /// By this language's formatters for amounts, or English's where its data lacks one.
    fn by_quantities<T>(&self, word: impl Fn(&QuantityFormats) -> Option<T>) -> Option<T> {
        word(&self.quantities).or_else(|| word(&QuantityFormats::english()))
    }

    #[must_use]
    pub fn language(&self) -> Language {
        self.language
    }

    /// What decides its words: the language, and the translations' version,
    /// which a pack installed or reloaded moves.
    #[must_use]
    pub fn wording(&self) -> (Language, u64) {
        (self.language, self.version)
    }

    /// The locale the language negotiated to among the catalogs.
    #[must_use]
    pub fn locale(&self) -> &Locale {
        self.inner.locale()
    }

    /// Format `descriptor`'s translation or its default, the default verbatim when formatting fails.
    #[must_use]
    pub fn format_message_to_string_or_default(
        &self,
        descriptor: MessageDescriptor,
        values: &Values<String>,
    ) -> String {
        self.inner
            .format_message_to_string_or_default(descriptor, values)
    }

    /// [`Self::format_message_to_string_or_default`] for a descriptor made at run time.
    #[must_use]
    pub fn format_message_to_string_or_default_ref(
        &self,
        descriptor: MessageDescriptorRef<'_>,
        values: &Values<String>,
    ) -> String {
        self.inner
            .format_message_to_string_or_default_ref(descriptor, values)
    }
}

impl fmt::Debug for Intl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Intl")
            .field("language", &self.language)
            .field("locale", self.locale())
            .finish_non_exhaustive()
    }
}
