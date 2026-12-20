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

use std::borrow::Cow;

use bmc_ui::TextTransform;

use super::{R, profile};
use crate::{Intl, Language, Translations, text_case};

fn formatter(language: Language) -> Intl {
    let (translations, report) = Translations::load(&[profile()]);
    assert!(report.is_clean(), "{report}");
    translations.formatter(language)
}

#[test]
fn english_cases_every_letter_or_only_the_first() {
    let intl = formatter(Language::EN_GB);
    assert_eq!(intl.cased("pm", TextTransform::Uppercase), "PM");
    assert_eq!(
        intl.cased("No Signal", TextTransform::Lowercase),
        "no signal"
    );
    assert_eq!(
        intl.cased("wed 24 Dec", TextTransform::FirstLetter),
        "Wed 24 Dec",
        "the rest stays as written"
    );
}

#[test]
fn text_left_as_written_is_borrowed() {
    let chinese = formatter(Language::ZH);
    assert!(
        matches!(
            chinese.cased("下午", TextTransform::Uppercase),
            Cow::Borrowed("下午")
        ),
        "a script without case has nothing to change"
    );
    assert!(matches!(
        formatter(Language::EN_GB).cased("pm", TextTransform::None),
        Cow::Borrowed("pm")
    ));
}

#[test]
fn each_language_capitalises_by_its_own_rules() -> R {
    for (tag, text, capitals, rule) in [
        ("tr", "i", "İ", "Turkish keeps the dot"),
        ("el", "άλφα", "ΑΛΦΑ", "Greek drops the accent"),
    ] {
        let language = Language::parse(tag)?;
        assert_eq!(
            text_case::cased(text, TextTransform::Uppercase, language),
            capitals,
            "{rule}"
        );
        assert_ne!(
            text_case::cased(text, TextTransform::Uppercase, Language::EN_GB),
            capitals,
            "English does not"
        );
    }
    Ok(())
}

#[test]
fn a_language_without_a_pack_cases_its_english_copy_as_english_does() -> R {
    assert_eq!(
        formatter(Language::parse("tr")?).cased("information", TextTransform::Uppercase),
        "INFORMATION",
        "Turkish rules would dot the capital I: `İNFORMATİON`"
    );
    Ok(())
}
