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

//! The device language the window-bar switcher selects.
//!
//! The gallery reads the packs a device profile ships and puts them in effect for every scene,
//! so a scene offers what such a device would.
//! It adds test packs no device ships, for languages that write figures and dates unlike the profile's.

use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use bmc_intl::{Intl, Language, Translations};
use gallery::GlobalKey;

/// The window bar's language switcher.
pub const LANGUAGE: GlobalKey<Language> = GlobalKey::new("Language");

const PROFILE_PACKS: &str = "../assets/intl/profile-languages";

/// Packs no device ships, carrying no translations:
/// languages that write figures and dates unlike those the profile has.
const TEST_PACKS: &str = "../assets/intl/test-languages";

static OFFERED: LazyLock<Vec<Language>> = LazyLock::new(|| {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tests = root.join(TEST_PACKS);
    let (translations, report) = Translations::load(&[
        root.join(PROFILE_PACKS),
        tests.clone(),
        root.join("..").join(bmc_intl_pseudo::PACK_ROOT),
    ]);
    if !report.is_clean() {
        tracing::warn!("{report}");
    }
    let mut languages = translations.languages();
    // By tag the test and pseudo-locales would sort in among the languages people read.
    languages.sort_by_key(|language| {
        let tested = tests.join(language.tag()).is_dir();
        (*language == Language::EN_XA, tested)
    });
    Translations::install(translations);
    languages
});

static SELECTED: Mutex<Language> = Mutex::new(Language::EN_GB);

/// The switcher's stand-in for a device that offers no languages:
/// `und` names none, and no pack can be filed under it.
pub(crate) static NO_LANGUAGES: LazyLock<Language> =
    LazyLock::new(|| Language::parse("und").expect("BUG: `und` is a tag"));

/// Every language the switcher offers: the profile's packs,
/// then the test packs, then the pseudo-locale's, loaded on first use.
#[must_use]
pub fn languages() -> &'static [Language] {
    &OFFERED
}

/// Make `language` the scenes' language, with the gallery's packs in effect.
/// Widgets read it from the system snapshot, which is per thread,
/// so it applies to the thread the scenes draw on.
pub(crate) fn select(language: Language) {
    LazyLock::force(&OFFERED);
    *SELECTED.lock().unwrap_or_else(PoisonError::into_inner) = language;
    bmc_wasm_sdk::system::set_current(
        bmc_wasm_sdk::system::SnapshotBuilder::new()
            .language(&spoken().tag())
            .build(),
    );
}

/// The language widgets format in: the selected one,
/// and [`Language::WITHOUT_LANGUAGES`] for a device that offers none.
pub(crate) fn spoken() -> Language {
    language().unwrap_or(Language::WITHOUT_LANGUAGES)
}

/// The language the switcher currently shows;
/// `None` for a device that offers no languages, as one without the i18n marker.
#[must_use]
pub fn language() -> Option<Language> {
    let selected = *SELECTED.lock().unwrap_or_else(PoisonError::into_inner);
    (selected != *NO_LANGUAGES).then_some(selected)
}

/// The formatter for the language the scenes are drawn in.
#[must_use]
pub fn intl() -> Arc<Intl> {
    bmc_intl::shared_formatter(spoken())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switcher_offers_british_english_first_the_profiles_packs_and_the_pseudo_locale_last() {
        let offered = languages();
        assert_eq!(offered.first(), Some(&Language::EN_GB));
        assert!(offered.contains(&Language::ZH), "{offered:?}");
        assert_eq!(
            offered.last(),
            Some(&Language::EN_XA),
            "after Chinese, which its tag would sort ahead of: {offered:?}"
        );
    }

    #[test]
    fn every_test_language_comes_between_the_profiles_packs_and_the_pseudo_locale() {
        let offered = languages();
        let positions = |packs: &str| -> Vec<usize> {
            std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(packs))
                .expect("BUG: the packs are in the repository")
                .map(|entry| entry.expect("BUG: a readable directory"))
                .filter(|entry| entry.path().is_dir())
                .map(|pack| {
                    let tag = pack.file_name();
                    offered
                        .iter()
                        .position(|language| *language.tag() == *tag.to_string_lossy())
                        .unwrap_or_else(|| panic!("{tag:?} is offered: {offered:?}"))
                })
                .collect()
        };
        let (profile, tests) = (positions(PROFILE_PACKS), positions(TEST_PACKS));
        let pseudo = offered.iter().position(|it| *it == Language::EN_XA);
        assert!(
            profile.iter().max() < tests.iter().min(),
            "Chinese first, though Basque's tag sorts ahead of it: {offered:?}"
        );
        assert!(tests.iter().max().copied() < pseudo, "{offered:?}");
    }

    // Selecting writes the process-wide `SELECTED`,
    // so a second test that selects would race this one.
    #[test]
    fn und_reads_as_a_device_without_languages_and_widgets_follow_the_selection() {
        let widgets_language = || {
            bmc_wasm_sdk::system::current()
                .language()
                .map(str::to_owned)
        };
        select(*NO_LANGUAGES);
        assert_eq!(language(), None);
        assert_eq!(
            widgets_language(),
            Some(Language::EN_US.tag()),
            "a device without languages formats in the American English of its own text"
        );
        select(Language::ZH);
        assert_eq!(language(), Some(Language::ZH));
        assert_eq!(widgets_language().as_deref(), Some("zh"));
    }
}
