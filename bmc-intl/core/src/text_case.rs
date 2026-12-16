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

//! Letter case as a language writes it:
//! Turkish `i` capitalises to `İ`, which `str::to_uppercase` cannot know.

use std::borrow::Cow;
use std::sync::LazyLock;

use bmc_ui::TextTransform;
use icu_casemap::options::{LeadingAdjustment, TitlecaseOptions, TrailingCase};
use icu_casemap::{CaseMapper, TitlecaseMapper};
use icu_locale_core::LanguageIdentifier;
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};

use crate::Language;
use crate::data::Data;

/// The case data is the same for every language,
/// which each call names, so one set serves them all.
struct Mappers {
    case: CaseMapper,
    title: TitlecaseMapper<CaseMapper>,
    category: CodePointMapData<GeneralCategory>,
}

static MAPPERS: LazyLock<Mappers> = LazyLock::new(|| {
    let data = Data::builtin();
    let provider = data.fallback_provider();
    Mappers {
        case: CaseMapper::try_new_with_buffer_provider(&provider)
            .expect("BUG: the base blob carries the case data the markers binary links"),
        title: TitlecaseMapper::try_new_with_buffer_provider(&provider)
            .expect("BUG: the base blob carries the titlecasing data the markers binary links"),
        category: CodePointMapData::try_new_with_buffer_provider(&provider)
            .expect("BUG: the base blob carries the general categories titlecasing links"),
    }
});

/// Where [`LeadingAdjustment::Auto`] starts titlecasing, as `icu_casemap` 2.4 defines it.
const FIRST_LETTER_GROUPS: GeneralCategoryGroup = GeneralCategoryGroup::Letter
    .union(GeneralCategoryGroup::Number)
    .union(GeneralCategoryGroup::Symbol)
    .union(GeneralCategoryGroup::PrivateUse);

/// Whether [`TextTransform::FirstLetter`] lands in `text`:
/// it holds a letter, number, symbol or private-use character.
/// A paragraph split into spans capitalises the span it would as one text.
#[must_use]
pub fn holds_first_letter(text: &str) -> bool {
    let category = MAPPERS.category.as_borrowed();
    text.chars()
        .any(|ch| FIRST_LETTER_GROUPS.contains(category.get(ch)))
}

/// `text` in `transform`'s case as `language` writes it, borrowed where nothing changes.
pub(crate) fn cased(text: &str, transform: TextTransform, language: Language) -> Cow<'_, str> {
    let language = LanguageIdentifier::from(language);
    match transform {
        TextTransform::None => Cow::Borrowed(text),
        TextTransform::Uppercase => MAPPERS
            .case
            .as_borrowed()
            .uppercase_to_string(text, &language),
        TextTransform::Lowercase => MAPPERS
            .case
            .as_borrowed()
            .lowercase_to_string(text, &language),
        TextTransform::FirstLetter => {
            // The rest stays as written: `wed 24 Dec` reads `Wed 24 Dec`, not `Wed 24 dec`.
            let mut first_only = TitlecaseOptions::default();
            first_only.leading_adjustment = Some(LeadingAdjustment::Auto);
            first_only.trailing_case = Some(TrailingCase::Unchanged);
            MAPPERS
                .title
                .as_borrowed()
                .titlecase_segment_to_string(text, &language, first_only)
        }
    }
}
