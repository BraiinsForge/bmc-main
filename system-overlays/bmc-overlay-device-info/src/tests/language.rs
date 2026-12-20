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

//! The language switch on the setup screens.

use super::*;

/// Czech, whose pack in [`install_languages`] brings a name and no flag.
fn czech() -> Language {
    Language::parse("cs").expect("BUG: `cs` is a tag")
}

/// Put the profile's packs and a flagless Czech pack in effect,
/// whatever packs the host has, so the switch shows flags and a name chip.
fn install_languages() {
    let flagless = tempfile::tempdir().expect("BUG: a temporary directory");
    std::fs::create_dir(flagless.path().join("cs")).expect("BUG: a writable temporary directory");
    std::fs::write(
        flagless.path().join("cs/info.json"),
        r#"{ "name": "Čeština" }"#,
    )
    .expect("BUG: a writable temporary directory");
    let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/intl/profile-languages");
    // A pack brings its CLDR data and the list of its markers, or it is refused.
    for file in ["cldr.postcard", "cldr.markers"] {
        std::fs::copy(
            profile.join("zh").join(file),
            flagless.path().join("cs").join(file),
        )
        .expect("BUG: the profile's zh pack carries its CLDR blob and marker list");
    }

    // Only the facts, read here and now, so the directory can go once they are.
    let (translations, report) =
        bmc_intl::Translations::read(&[profile, flagless.path().to_owned()]);

    assert!(report.is_clean(), "{report}");
    bmc_intl::Translations::install(translations);
}

/// The first setup's screen with its AP up, on a device that offers every installed pack
/// and speaks British English.
fn setup_start_in_british() -> DeviceInfoOverlay {
    install_languages();
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));
    overlay.on_languages(&bmc_intl::Translations::shared().languages());
    overlay.on_language(Some(Language::EN_GB));
    let _ = overlay.tick(t0());
    overlay
}

fn switch_showing(current: Language) -> LanguageSwitch {
    LanguageSwitch::Shown {
        current: Some(current),
    }
}

pub(super) fn chip_center(overlay: &mut DeviceInfoOverlay, language: Language) -> (f64, f64) {
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    let rect = overlay
        .render_state
        .element_bounds(&ui::language_key(language))
        .unwrap_or_else(|| panic!("{language} has no chip on screen"));
    let (x, y) = rect.centre();
    (f64::from(x), f64::from(y))
}

/// The offered languages a fresh render lays out a chip for.
fn chips_laid_out(overlay: &mut DeviceInfoOverlay) -> Vec<Language> {
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    bmc_intl::Translations::shared()
        .languages()
        .into_iter()
        .filter(|&language| {
            overlay
                .render_state
                .element_bounds(&ui::language_key(language))
                .is_some()
        })
        .collect()
}

/// Which of `candidates` a fresh render lays out a chip for, left to right.
fn chips_in_order(overlay: &mut DeviceInfoOverlay, candidates: &[Language]) -> Vec<Language> {
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    let mut laid_out: Vec<(f32, Language)> = candidates
        .iter()
        .filter_map(|&language| {
            overlay
                .render_state
                .element_bounds(&ui::language_key(language))
                .map(|rect| (rect.x, language))
        })
        .collect();
    laid_out.sort_by(|a, b| a.0.total_cmp(&b.0));
    laid_out.into_iter().map(|(_, language)| language).collect()
}

#[test]
fn a_tap_on_another_language_asks_for_it_once() {
    let mut overlay = setup_start_in_british();

    let american = chip_center(&mut overlay, Language::EN_US);
    assert_eq!(
        tap(&mut overlay, american).next,
        NextFrame::Rebuild,
        "the choice is drawn at once, without waiting for the device"
    );
    assert_eq!(
        overlay.drain_localization_requests(),
        vec![LocalizationRequest::SetLanguage(Language::EN_US)]
    );
    assert_eq!(
        overlay.language_switch(),
        switch_showing(Language::EN_US),
        "shown as current before the device answers"
    );

    overlay.on_language(Some(Language::EN_US));
    let _ = tap(&mut overlay, american);
    assert!(
        overlay.drain_localization_requests().is_empty(),
        "spoken now, so the same tap asks for nothing"
    );
}

#[test]
fn the_device_has_the_last_word_on_what_the_switch_shows() {
    let mut overlay = setup_start_in_british();
    let american = chip_center(&mut overlay, Language::EN_US);
    let _ = tap(&mut overlay, american);
    overlay.dirty = false;

    overlay.on_language(Some(Language::EN_GB));

    assert_eq!(
        overlay.language_switch(),
        switch_showing(Language::EN_GB),
        "refused: the device answered with what it speaks"
    );
    assert!(overlay.dirty, "the switch is drawn again");
}

#[test]
fn a_device_speaking_none_it_offers_keeps_the_switch_with_no_chip_current() {
    let mut overlay = setup_start_in_british();

    overlay.on_language(None);

    assert_eq!(
        overlay.language_switch(),
        LanguageSwitch::Shown { current: None }
    );
    let british = chip_center(&mut overlay, Language::EN_GB);
    let _ = tap(&mut overlay, british);
    assert_eq!(
        overlay.drain_localization_requests(),
        vec![LocalizationRequest::SetLanguage(Language::EN_GB)],
        "no chip is current, so any asks"
    );
}

#[test]
fn no_switch_on_a_device_that_never_offers_its_languages() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));
    let _ = overlay.tick(t0());

    assert_eq!(overlay.language_switch(), LanguageSwitch::Hidden);
    assert_eq!(chips_laid_out(&mut overlay), Vec::<Language>::new());
}

#[test]
fn a_set_up_device_redoing_its_wifi_offers_no_switch() {
    install_languages();
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_access_point(Some(&setup_ap()));
    overlay.on_languages(&bmc_intl::Translations::shared().languages());
    overlay.on_language(Some(Language::EN_GB));
    let _ = overlay.tick(t0());

    assert_eq!(overlay.language_switch(), LanguageSwitch::Hidden);
    assert_eq!(chips_laid_out(&mut overlay), Vec::<Language>::new());
}

#[test]
fn the_setup_screen_speaks_the_device_language_over_the_framework_formatter() {
    let drawn_in = |language| {
        let mut overlay = setup_start_in_british();
        overlay.on_language(Some(language));
        let mut recorder = recorder_for(PANEL);
        let _ = overlay.render(&mut recorder, PANEL, &english(), FrameKind::Fresh);
        recorder
    };
    let english = drawn_in(Language::EN_GB);
    let english = english.drawn_texts();
    let chinese = drawn_in(Language::ZH);
    let chinese = chinese.drawn_texts();

    let eyebrow = "Initial Setup";
    assert!(english.contains(&eyebrow), "{english:?}");
    assert!(
        !chinese.contains(&eyebrow) && chinese.len() == english.len(),
        "the setup screen must speak the device language, not the formatter's: {chinese:?}"
    );
}

/// The wide tier only: the compact tier's one line runs past its column
/// from the fourth chip, a layout the switch keeps until its design is approved.
#[test]
fn every_offered_language_has_a_chip_on_the_deck_panel() {
    let mut overlay = setup_start_in_british();
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );

    let offered = bmc_intl::Translations::shared().languages();
    assert!(
        offered.contains(&Language::ZH) && offered.contains(&czech()),
        "the fixture's packs are in effect: {offered:?}"
    );
    #[expect(
        clippy::cast_precision_loss,
        reason = "a panel edge is a few thousand pixels, exact in f32"
    )]
    let (width, height) = (PANEL.width as f32, PANEL.height as f32);
    for language in offered {
        let rect = overlay
            .render_state
            .element_bounds(&ui::language_key(language))
            .unwrap_or_else(|| panic!("{language} has no chip"));
        assert!(
            rect.x >= 0.0 && rect.y >= 0.0 && rect.right() <= width && rect.bottom() <= height,
            "{rect:?} is off the panel"
        );
    }
}

#[test]
fn every_offered_language_fits_beside_the_network_list() {
    install_languages();
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));
    overlay.on_wifi_network(&entry(1, "HomeNet"));
    overlay.on_wifi_scan_done();
    overlay.on_languages(&bmc_intl::Translations::shared().languages());
    overlay.on_language(Some(Language::EN_GB));
    let _ = overlay.tick(t0());
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );

    let row = overlay
        .render_state
        .element_bounds(&ui::ListKey::network(&entry(1, "HomeNet")).key())
        .expect("BUG: the list shows its network");
    for language in bmc_intl::Translations::shared().languages() {
        let chip = overlay
            .render_state
            .element_bounds(&ui::language_key(language))
            .unwrap_or_else(|| panic!("{language} has no chip"));
        assert!(
            chip.x >= 0.0 && chip.right() <= row.x,
            "{language}'s chip {chip:?} leaves the rail before the list at {row:?}"
        );
    }
}

#[test]
fn a_press_on_a_switch_that_goes_away_is_released_by_its_lift() {
    let mut overlay = setup_start_in_british();
    let american = chip_center(&mut overlay, Language::EN_US);
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: american.0,
        y: american.1,
    });
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    let chip = ui::language_key(Language::EN_US);
    assert!(
        overlay.render_state.tree.is_pressed(&chip),
        "the press lands on the chip"
    );

    overlay.on_access_point(None);
    assert_eq!(
        overlay.language_switch(),
        LanguageSwitch::Hidden,
        "the switch is gone"
    );
    overlay.on_touch(TouchEvent::Up { id: 0 });
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );

    assert!(
        !overlay.render_state.tree.is_pressed(&chip),
        "the lift ends the press the switch took"
    );
    assert!(overlay.drain_localization_requests().is_empty());
}

#[test]
fn the_switch_shows_what_the_device_offers_not_every_pack_it_reads() {
    let mut overlay = setup_start_in_british();
    assert!(
        chips_laid_out(&mut overlay).contains(&czech()),
        "offered with every pack this process reads"
    );

    let french = Language::parse("fr").expect("BUG: `fr` is a tag");
    let offered = [Language::ZH, Language::EN_GB, french];

    overlay.on_languages(&offered);

    assert_eq!(
        chips_in_order(
            &mut overlay,
            &[czech(), Language::EN_GB, Language::ZH, french]
        ),
        offered,
        "bmc's list in bmc's order: no cs, and fr though this process has no pack for it"
    );
}

#[test]
fn a_tap_on_a_language_named_without_a_flag_asks_for_it() {
    let mut overlay = setup_start_in_british();

    let at = chip_center(&mut overlay, czech());
    let _ = tap(&mut overlay, at);

    assert_eq!(
        overlay.drain_localization_requests(),
        vec![LocalizationRequest::SetLanguage(czech())]
    );
}
