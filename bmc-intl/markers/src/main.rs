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

//! Built, never run: `icu4x-datagen --markers-for-bin` reads off this binary
//! the ICU4X data `bmc-intl` can request,
//! and the base blob and every pack's blob carry exactly that.
//!
//! It makes the calls `bmc-intl` makes, over a blob read at run time so none is optimised out.
//! It cannot be `bmc-intl` itself, which embeds the base blob this writes.
//! A formatter `bmc-intl` starts using is added here, and the blobs written again,
//! each with the list of its markers, by which a device refuses a pack cut
//! without the new data rather than formatting from root's.

use std::collections::HashMap;
use std::sync::Arc;

use formatjs_intl::{Intl, IntlContext, MessageCatalog, MessageDescriptorRef};
use icu_calendar::Gregorian;
use icu_casemap::options::{TitlecaseOptions, TrailingCase};
use icu_casemap::{CaseMapper, TitlecaseMapper};
use icu_datetime::fieldsets::enums::{CalendarPeriodFieldSet, DateFieldSet};
use icu_datetime::fieldsets::{ET, T, YM, YMDE};
use icu_datetime::input::{Date, DateTime, Time};
use icu_datetime::pattern::{FixedCalendarDateTimeNames, MonthNameLength, WeekdayNameLength};
use icu_datetime::preferences::HourCycle;
use icu_datetime::provider::semantic_skeletons::DatetimePatternsGlueV1;
use icu_datetime::provider::semantic_skeletons::marker_attrs::PATTERN_MEDIUM_DT;
use icu_datetime::range::FixedCalendarDateRangeFormatter;
use icu_datetime::{
    DateTimeFormatterPreferences, FixedCalendarDateTimeFormatter, NoCalendarFormatter,
};
use icu_experimental::dimension::provider::currency::essentials::CurrencyEssentialsV1;
use icu_experimental::relativetime::{RelativeTimeFormatter, RelativeTimeFormatterOptions};
use icu_list::ListFormatter;
use icu_list::options::{ListFormatterOptions, ListLength};
use icu_locale::{LanguageIdentifier, LocaleExpander};
use icu_provider::buf::AsDeserializingBufferProvider;
use icu_provider::{DataIdentifierBorrowed, DataLocale, DataProvider, DataRequest};
use icu_provider_blob::BlobDataProvider;

/// The currency patterns a pack is checked by,
/// read straight from the data, as `bmc-intl` reads them.
fn currency_patterns(provider: &BlobDataProvider, english: &LanguageIdentifier) -> usize {
    let locale = DataLocale::from(english);
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_locale(&locale),
        ..DataRequest::default()
    };
    DataProvider::<CurrencyEssentialsV1>::load(&provider.as_deserializing(), request)
        .expect("BUG: currency data, though this is never run")
        .payload
        .get()
        .patterns
        .len()
}

/// The pattern joining a date and a time, read
/// straight from the data, as `bmc-intl` reads it.
fn date_time_glue(provider: &BlobDataProvider, english: &LanguageIdentifier) -> usize {
    let locale = DataLocale::from(english);
    let request = DataRequest {
        id: DataIdentifierBorrowed::for_marker_attributes_and_locale(PATTERN_MEDIUM_DT, &locale),
        ..DataRequest::default()
    };
    DataProvider::<DatetimePatternsGlueV1>::load(&provider.as_deserializing(), request)
        .expect("BUG: date and time glue, though this is never run")
        .payload
        .get()
        .pattern
        .items
        .len()
}

/// A time, then a weekday with it, on a 12-hour clock,
/// where the day period's text and place come from.
fn times(
    provider: &BlobDataProvider,
    prefs: DateTimeFormatterPreferences,
    day: Date<Gregorian>,
) -> [String; 2] {
    let mut twelve_hour = prefs;
    twelve_hour.hour_cycle = Some(HourCycle::H12);
    let nine_forty_one = Time::try_new(9, 41, 0, 0).expect("BUG: a valid time");
    let time =
        NoCalendarFormatter::<T>::try_new_with_buffer_provider(provider, twelve_hour, T::hm())
            .expect("BUG: time data, though this is never run")
            .format(&nine_forty_one)
            .to_string();
    let weekday_time =
        FixedCalendarDateTimeFormatter::<Gregorian, _>::try_new_with_buffer_provider(
            provider,
            twelve_hour,
            ET::medium(),
        )
        .expect("BUG: weekday and time data, though this is never run")
        .format(&DateTime {
            date: day,
            time: nine_forty_one,
        })
        .to_string();
    [time, weekday_time]
}

fn cased(provider: &BlobDataProvider, english: &LanguageIdentifier) -> [String; 2] {
    let capitals = CaseMapper::try_new_with_buffer_provider(provider)
        .expect("BUG: case-mapping data, though this is never run")
        .as_borrowed()
        .uppercase_to_string("am", english)
        .into_owned();
    let mut leading_only = TitlecaseOptions::default();
    leading_only.trailing_case = Some(TrailingCase::Unchanged);
    let first_letter = TitlecaseMapper::try_new_with_buffer_provider(provider)
        .expect("BUG: titlecasing data, though this is never run")
        .as_borrowed()
        .titlecase_segment_to_string("miércoles", english, leading_only)
        .into_owned();
    [capitals, first_letter]
}

fn unit_list(provider: &BlobDataProvider, english: &LanguageIdentifier) -> String {
    ListFormatter::try_new_unit_with_buffer_provider(
        provider,
        english.into(),
        ListFormatterOptions::default().with_length(ListLength::Narrow),
    )
    .expect("BUG: unit-list data, though this is never run")
    .format(["2d", "3h"].iter())
    .to_string()
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("BUG: a blob path, though this is never run");
    let blob = std::fs::read(path).expect("BUG: a readable blob, though this is never run");
    let provider = BlobDataProvider::try_new_from_blob(blob.into_boxed_slice())
        .expect("BUG: an ICU4X blob, though this is never run");

    let expander = LocaleExpander::try_new_extended_with_buffer_provider(&provider)
        .expect("BUG: likely subtags, though this is never run");

    // Each relative-time unit and width is a marker of its own.
    let english: LanguageIdentifier = "en".parse().expect("BUG: `en` is a locale");
    let options = RelativeTimeFormatterOptions::default();
    let relative = [
        RelativeTimeFormatter::try_new_narrow_second_with_buffer_provider,
        RelativeTimeFormatter::try_new_narrow_minute_with_buffer_provider,
        RelativeTimeFormatter::try_new_narrow_hour_with_buffer_provider,
        RelativeTimeFormatter::try_new_narrow_day_with_buffer_provider,
        RelativeTimeFormatter::try_new_long_second_with_buffer_provider,
        RelativeTimeFormatter::try_new_long_minute_with_buffer_provider,
        RelativeTimeFormatter::try_new_long_hour_with_buffer_provider,
        RelativeTimeFormatter::try_new_long_day_with_buffer_provider,
    ]
    .map(|new| {
        new(&provider, (&english).into(), options)
            .expect("BUG: relative-time data, though this is never run")
            .format(2_i64.into())
            .to_string()
    });

    // A formatter's field-set type decides the data it links:
    // the two dynamic ones link every shape they can take, single dates and ranges alike.
    let prefs = DateTimeFormatterPreferences::from(&english);
    let start = Date::try_new_gregorian(2025, 12, 24).expect("BUG: a valid Gregorian date");
    let end = Date::try_new_gregorian(2026, 1, 2).expect("BUG: a valid Gregorian date");
    let with_day = DateFieldSet::YMDE(YMDE::long());
    let without_day = CalendarPeriodFieldSet::YM(YM::long());
    let dates = [
        FixedCalendarDateTimeFormatter::<Gregorian, _>::try_new_with_buffer_provider(
            &provider, prefs, with_day,
        )
        .expect("BUG: date data, though this is never run")
        .format(&start)
        .to_string(),
        FixedCalendarDateTimeFormatter::<Gregorian, _>::try_new_with_buffer_provider(
            &provider,
            prefs,
            without_day,
        )
        .expect("BUG: date data, though this is never run")
        .format(&start)
        .to_string(),
        FixedCalendarDateRangeFormatter::<Gregorian, _>::try_new_with_buffer_provider(
            &provider, prefs, with_day,
        )
        .expect("BUG: date range data, though this is never run")
        .format(&start, &end)
        .to_string(),
        FixedCalendarDateRangeFormatter::<Gregorian, _>::try_new_with_buffer_provider(
            &provider,
            prefs,
            without_day,
        )
        .expect("BUG: date range data, though this is never run")
        .format(&start, &end)
        .to_string(),
    ];

    // A fixed layout's names, loaded apart from any field set.
    let mut names =
        FixedCalendarDateTimeNames::<Gregorian, DateFieldSet>::try_new_with_buffer_provider(
            &provider, prefs,
        )
        .expect("BUG: digit data, though this is never run");
    names
        .load_month_names(&provider.as_deserializing(), MonthNameLength::Abbreviated)
        .expect("BUG: month names, though this is never run")
        .load_weekday_names(&provider.as_deserializing(), WeekdayNameLength::Abbreviated)
        .expect("BUG: weekday names, though this is never run");

    let times = times(&provider, prefs, start);
    let glue = date_time_glue(&provider, &english);

    let cased = cased(&provider, &english);
    let currency_patterns = currency_patterns(&provider, &english);

    let unit_list = unit_list(&provider, &english);

    let context = IntlContext::try_with_provider(provider)
        .expect("BUG: locale fallback data, though this is never run");

    let mut catalog = MessageCatalog::new();
    catalog
        .insert("en", HashMap::new())
        .expect("BUG: `en` is a locale");

    // Every formatter a catalog may need, the way the loader checks a pack.
    let checked = context.check_catalog(&catalog);
    let intl = Intl::try_new_with_context(["en"], "en", Arc::new(catalog), &context)
        .expect("BUG: an `en` catalog, though this is never run");
    let spoken = intl.format_message_to_string_or_default_ref(
        MessageDescriptorRef::new("probe", "{n, plural, one {{n} probe} other {{n} probes}}"),
        &HashMap::from([("n".to_owned(), 2_i64.into())]),
    );

    let mut locale = "zh".parse().expect("BUG: `zh` is a locale");
    expander.maximize(&mut locale);
    println!(
        "{spoken} {locale} {checked:?} {relative:?} {dates:?} {names:?} {times:?} {glue} \
         {cased:?} {currency_patterns} {unit_list}"
    );
}
