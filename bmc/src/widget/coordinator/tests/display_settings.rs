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

//! The night mode and language settings a display hears.

use super::*;

#[test]
fn night_mode_reads_until_on_the_owners_clock() {
    use bmc_shared_time::time::TimeSystem;
    use bmc_shared_utils::typography::NARROW_NBSP;

    let at = |hour, minute| {
        chrono::NaiveTime::from_hms_opt(hour, minute, 0).expect("BUG: a time of day")
    };
    let schedule = crate::config::NightModeConfig {
        enabled: true,
        from: at(22, 30),
        to: at(6, 30),
        brightness_pct: 0,
        sound_volume_pct: 0,
        led_enabled: false,
        screen_off_timeout_secs: None,
    };
    let on_clock = |time_system| {
        let mut localization = LocalizationConfig::default();
        localization.time_system = time_system;
        localization
    };
    let twelve_hour = on_clock(TimeSystem::Hour12);
    let twenty_four_hour = on_clock(TimeSystem::Hour24);
    let disabled = crate::config::NightModeConfig {
        enabled: false,
        ..schedule.clone()
    };

    assert_eq!(
        night_mode_until(true, &schedule, &twelve_hour, None),
        Some(format!("6:30{NARROW_NBSP}AM")),
        "on, it lasts until the window ends, spoken without languages, not in the stored British"
    );
    assert_eq!(
        night_mode_until(
            true,
            &schedule,
            &twelve_hour,
            Some(&[bmc_intl::Language::EN_GB, bmc_intl::Language::EN_US])
        ),
        Some(format!("6:30{NARROW_NBSP}am")),
        "offered, the stored British is spoken"
    );
    assert_eq!(
        night_mode_until(false, &schedule, &twenty_four_hour, None).as_deref(),
        Some("22:30"),
        "off, it lasts until the window starts"
    );
    assert_eq!(night_mode_until(false, &disabled, &twelve_hour, None), None);
}

#[test]
fn the_display_hears_the_language_list_only_from_a_device_that_offers_them() {
    let config = LocalizationConfig::default();
    let mut without = Coordinator::localization_updates(&config, None);
    assert_eq!(
        without.pop(),
        Some(SettingUpdate::Language(Some(bmc_intl::Language::EN_US))),
        "a device without languages speaks the American English of its own text"
    );
    assert!(
        !without.iter().any(|update| matches!(
            update,
            SettingUpdate::Language(_) | SettingUpdate::Languages(_)
        )),
        "{without:?}"
    );
    let offered = vec![bmc_intl::Language::EN_GB, bmc_intl::Language::ZH];
    let updates = Coordinator::localization_updates(&config, Some(offered.clone()));
    assert_eq!(updates[..without.len()], without[..]);
    assert_eq!(
        updates[without.len()..],
        [
            SettingUpdate::Languages(offered),
            SettingUpdate::Language(Some(bmc_intl::Language::EN_GB)),
        ],
        "the offered languages come before the language"
    );
}

#[test]
fn a_stored_language_the_device_no_longer_offers_reaches_the_display_as_none() {
    let mut stored = serde_json::to_value(LocalizationConfig::default())
        .expect("BUG: the default section serialises");
    stored["language"] = serde_json::json!("zh");
    let config: LocalizationConfig =
        serde_json::from_value(stored).expect("BUG: a stored zh section parses");
    assert_eq!(config.language(), bmc_intl::Language::ZH);
    let offered = vec![bmc_intl::Language::EN_GB, bmc_intl::Language::EN_US];
    let updates = Coordinator::localization_updates(&config, Some(offered));
    assert_eq!(updates.last(), Some(&SettingUpdate::Language(None)));
}

#[test]
fn under_follow_a_display_offered_languages_hears_follow_and_one_without_todays_defaults() {
    use bmc_shared_time::time::{DateFormat, DateLayout};
    use bmc_shared_utils::number_format::{NumberFormat, NumberStyle};

    let mut config = LocalizationConfig::default();
    config.date_format = DateLayout::FollowLanguage;
    config.number_format = NumberStyle::FollowLanguage;
    let offered = vec![bmc_intl::Language::EN_GB, bmc_intl::Language::EN_US];

    let told = Coordinator::localization_updates(&config, Some(offered));
    assert!(
        told.contains(&SettingUpdate::DateFormat(DateLayout::FollowLanguage))
            && told.contains(&SettingUpdate::NumberFormat(NumberStyle::FollowLanguage)),
        "{told:?}"
    );
    let untold = Coordinator::localization_updates(&config, None);
    assert!(
        untold.contains(&SettingUpdate::DateFormat(DateLayout::Fixed(
            DateFormat::DdMmYyyyDot
        ))) && untold.contains(&SettingUpdate::NumberFormat(NumberStyle::Fixed(
            NumberFormat::SpaceGroupCommaDecimal
        ))),
        "{untold:?}"
    );
}
