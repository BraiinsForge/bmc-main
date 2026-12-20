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

//! The languages a fixture is recorded and replayed in.

use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Result, bail};
use bmc_intl::{Language, LoadReport, Translations};

use crate::unified_fixture::{UnifiedEvent, UnifiedFixture};

/// Holds `assets/intl`: a store path in the Nix `capture` package, else the checkout.
const PACKS_ROOT: &str = match option_env!("BMC_FIXTURE_LANGUAGES_ROOT") {
    Some(root) => root,
    None => concat!(env!("CARGO_MANIFEST_DIR"), "/.."),
};

#[derive(Debug)]
pub struct FixtureLanguages {
    /// The built-in Englishes, then the packs'.
    pub offered: Vec<Language>,
    pub report: LoadReport,
}

/// The profile's packs and the pseudo-locale's,
/// installed as the host's translations on first use.
///
/// `BMC_LANGUAGES_PATH` has no say, so a replay
/// renders the same on every machine.
pub static FIXTURE_LANGUAGES: LazyLock<FixtureLanguages> = LazyLock::new(|| {
    let root = Path::new(PACKS_ROOT);
    let (translations, report) = Translations::load(&[
        root.join("assets/intl/profile-languages"),
        root.join(bmc_intl_pseudo::PACK_ROOT),
    ]);
    let offered = translations.languages();
    Translations::install(translations);
    FixtureLanguages { offered, report }
});

/// Refuse a fixture that asks for a language not offered, and any fixture
/// while a pack is damaged: what the packs lack would come out in
/// a fallback's words, a frame no device should draw.
pub fn validate_languages(fixture: &UnifiedFixture, languages: &FixtureLanguages) -> Result<()> {
    let FixtureLanguages { offered, report } = languages;
    if !report.is_clean() {
        bail!("the language packs did not load cleanly\n{report}");
    }

    let check = |place: &str, language: Language| {
        if !offered.contains(&language) {
            let offered: Vec<_> = offered.iter().map(|language| language.tag()).collect();
            bail!(
                "{place}: no language pack for `{language}`, the languages offered are {}",
                offered.join(", ")
            );
        }
        Ok(())
    };

    check(
        "header.initial_system",
        fixture.header.initial_system.settings.language,
    )?;
    for (i, event) in fixture.events.iter().enumerate() {
        if let UnifiedEvent::SystemDelivery { system } = &event.event {
            check(&format!("events[{i}]"), system.settings.language)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(header: &str, delivered: &str) -> UnifiedFixture {
        serde_json::from_value(serde_json::json!({
            "header": {
                "time": "2026-03-10T18:00:00+00:00",
                "initial_system": { "settings": { "language": header } },
            },
            "events": [{
                "at_ms": 0,
                "type": "system_delivery",
                "system": { "settings": { "language": delivered } },
            }],
        }))
        .expect("BUG: the fixture parses")
    }

    fn offering(offered: &[Language]) -> FixtureLanguages {
        FixtureLanguages {
            offered: offered.to_vec(),
            report: LoadReport::default(),
        }
    }

    #[test]
    fn the_profiles_packs_and_the_pseudo_locale_are_offered_and_installed() {
        let FixtureLanguages { offered, report } = &*FIXTURE_LANGUAGES;
        assert!(report.is_clean(), "{report}");
        assert!(offered.contains(&Language::ZH), "{offered:?}");
        assert!(offered.contains(&Language::EN_XA), "{offered:?}");
        let installed = Translations::shared().languages();
        assert!(installed.contains(&Language::ZH), "{installed:?}");
    }

    #[test]
    fn a_fixture_in_offered_languages_passes() {
        validate_languages(
            &fixture("en-GB", "zh"),
            &offering(&[Language::EN_GB, Language::ZH]),
        )
        .expect("BUG: both languages are offered");
    }

    #[test]
    fn a_damaged_pack_refuses_even_an_english_fixture() {
        let damaged = FixtureLanguages {
            report: LoadReport {
                skipped: vec!["zh/units.postcard: unreadable".to_owned()],
                ..LoadReport::default()
            },
            ..offering(&[Language::EN_GB, Language::ZH])
        };
        let refusal = validate_languages(&fixture("en-GB", "en-GB"), &damaged)
            .expect_err("BUG: a pack is damaged")
            .to_string();
        assert!(refusal.contains("zh/units.postcard"), "{refusal}");
    }

    #[test]
    fn a_header_in_a_language_without_a_pack_is_refused_by_name() {
        let refusal = validate_languages(&fixture("zh", "en-GB"), &offering(&[Language::EN_GB]))
            .expect_err("BUG: no pack holds the header's language")
            .to_string();
        assert!(refusal.contains("header.initial_system"), "{refusal}");
        assert!(refusal.contains("`zh`"), "{refusal}");
    }

    #[test]
    fn a_delivery_in_a_language_without_a_pack_is_refused_by_name() {
        let refusal = validate_languages(&fixture("en-GB", "zh"), &offering(&[Language::EN_GB]))
            .expect_err("BUG: no pack holds the delivered language")
            .to_string();
        assert!(refusal.contains("events[0]"), "{refusal}");
        assert!(refusal.contains("`zh`"), "{refusal}");
    }
}
