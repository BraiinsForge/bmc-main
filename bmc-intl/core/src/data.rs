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

//! CLDR data, composed at run time from blobs.
//!
//! The embedded base blob holds English, root and the locale-fallback data;
//! every other language's comes from its pack.
//! The base blob answers first, so no pack can change English or root.

use std::sync::{Arc, LazyLock};

use formatjs_intl::IntlContext;
use icu_datetime::provider::range_patterns::DatetimePatternsRangeGlueV1;
use icu_datetime::provider::semantic_skeletons::DatetimePatternsGlueV1;
use icu_locale::{LocaleExpander, LocaleFallbacker};
use icu_locale_core::LanguageIdentifier;
use icu_locale_core::subtags::Language as LanguageSubtag;
use icu_provider::buf::{AsDeserializingBufferProvider, BufferProvider};
use icu_provider::{
    DataError, DataErrorKind, DataIdentifierBorrowed, DataLocale, DataMarkerAttributes,
    DataMarkerInfo, DataPayload, DataProvider, DataRequest,
};
use icu_provider_adapters::fallback::LocaleFallbackProvider;
use icu_provider_adapters::filter::FilterDataProvider;
use icu_provider_adapters::fork::MultiForkByErrorProvider;
use icu_provider_adapters::fork::predicates::ForkByErrorPredicate;
use icu_provider_blob::BlobDataProvider;

use crate::{Language, units};

const BASE: &[u8] = bmc_shared_utils::include_lfs!("../../../assets/intl/cldr-base.postcard");
const BASE_UNITS: &[u8] =
    bmc_shared_utils::include_lfs!("../../../assets/intl/units-base.postcard");

/// The locale fallback of the base blob, decoded once:
/// no pack answers for it, as a pack's layer answers for its own language alone.
pub(crate) fn builtin_fallbacker() -> &'static LocaleFallbacker {
    static FALLBACKER: LazyLock<LocaleFallbacker> = LazyLock::new(|| Data::builtin().fallbacker());
    &FALLBACKER
}

/// English's unit patterns, read in place from the base data once, on first use.
pub(crate) fn builtin_units() -> units::Loaded {
    static UNITS: LazyLock<units::Loaded> = LazyLock::new(|| {
        units::load_static(BASE_UNITS).expect("BUG: `just intl::cldr-data` writes valid units")
    });
    UNITS.clone()
}

/// A blob behind the requests it may answer.
type Layer = FilterDataProvider<
    BlobDataProvider,
    Box<dyn Fn(DataIdentifierBorrowed<'_>) -> bool + Send + Sync>,
>;

type Blobs = MultiForkByErrorProvider<Layer, MissingData>;

fn embedded() -> Layer {
    FilterDataProvider {
        inner: BlobDataProvider::try_new_from_static_blob(BASE)
            .expect("BUG: `just intl::cldr-data` writes valid blobs"),
        predicate: Box::new(|_| true),
        filter_name: "embedded",
    }
}

/// Answering for `language` alone, whatever else the blob carries.
fn pack(language: Language, blob: BlobDataProvider) -> Layer {
    let primary: LanguageSubtag = LanguageIdentifier::from(language).language;
    FilterDataProvider {
        inner: blob,
        predicate: Box::new(move |id| id.locale.language == primary),
        filter_name: "another language's pack",
    }
}

/// Falls through to the next blob whether this one lacks the locale or the marker:
/// a pack made for another BMC application can miss a marker altogether.
#[derive(Debug)]
struct MissingData;

impl ForkByErrorPredicate for MissingData {
    const UNIT_ERROR: DataErrorKind = DataErrorKind::IdentifierNotFound;

    fn test(&self, _: DataMarkerInfo, _: Option<DataRequest<'_>>, err: DataError) -> bool {
        matches!(
            err.kind,
            DataErrorKind::IdentifierNotFound | DataErrorKind::MarkerNotFound
        )
    }
}

pub struct Data {
    blobs: Arc<Blobs>,
}

impl std::fmt::Debug for Data {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Data")
            .field("blobs", &self.blobs.inner().len())
            .finish_non_exhaustive()
    }
}

impl Data {
    pub(crate) fn with_packs(packs: Vec<(Language, BlobDataProvider)>) -> Self {
        let mut blobs = vec![embedded()];
        blobs.extend(
            packs
                .into_iter()
                .map(|(language, blob)| pack(language, blob)),
        );
        Self {
            blobs: Arc::new(MultiForkByErrorProvider::new_with_predicate(
                blobs,
                MissingData,
            )),
        }
    }

    /// The embedded blob alone, composed once.
    #[must_use]
    pub fn builtin() -> Arc<Self> {
        static BUILTIN: LazyLock<Arc<Data>> =
            LazyLock::new(|| Arc::new(Data::with_packs(Vec::new())));
        BUILTIN.clone()
    }

    /// With a parse cache of its own.
    #[must_use]
    pub fn context(&self) -> IntlContext {
        IntlContext::try_with_provider(self.blobs.clone())
            .expect("BUG: the base blob carries the locale-fallback data")
    }

    /// The blobs along CLDR's fallback chain, as formatjs reads them:
    /// `zh-SG` takes `zh`'s data, and a language no blob speaks takes root's.
    pub(crate) fn fallback_provider(&self) -> impl BufferProvider + '_ {
        LocaleFallbackProvider::new(&*self.blobs, builtin_fallbacker().clone())
    }

    /// The pattern `language` joins a date and a time with at `length`,
    /// one of the `*_DT` attributes, along CLDR's fallback chain.
    pub(crate) fn date_time_glue(
        &self,
        language: Language,
        length: &DataMarkerAttributes,
    ) -> Result<DataPayload<DatetimePatternsGlueV1>, DataError> {
        let locale = DataLocale::from(&LanguageIdentifier::from(language));
        let request = DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes_and_locale(length, &locale),
            ..DataRequest::default()
        };
        DataProvider::<DatetimePatternsGlueV1>::load(
            &self.fallback_provider().as_deserializing(),
            request,
        )
        .map(|response| response.payload)
    }

    /// The pattern joining a range's two ends where `language`
    /// has none for the range itself, along CLDR's fallback chain.
    pub(crate) fn date_range_glue(
        &self,
        language: Language,
    ) -> Result<DataPayload<DatetimePatternsRangeGlueV1>, DataError> {
        let locale = DataLocale::from(&LanguageIdentifier::from(language));
        let request = DataRequest {
            id: DataIdentifierBorrowed::for_locale(&locale),
            ..DataRequest::default()
        };
        DataProvider::<DatetimePatternsRangeGlueV1>::load(
            &self.fallback_provider().as_deserializing(),
            request,
        )
        .map(|response| response.payload)
    }

    pub(crate) fn expander(&self) -> LocaleExpander {
        LocaleExpander::try_new_extended_with_buffer_provider(&*self.blobs)
            .expect("BUG: the base blob carries the likely subtags")
    }

    pub(crate) fn fallbacker(&self) -> LocaleFallbacker {
        LocaleFallbacker::try_new_with_buffer_provider(&*self.blobs)
            .expect("BUG: the base blob carries the locale-fallback data")
    }
}
