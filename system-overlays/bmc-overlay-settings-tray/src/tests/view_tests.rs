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

use bmc_system_overlay::{DeclineReason, Language, Snapshot};

use super::*;
use crate::*;

#[test]
fn view_contains_runtime_state_and_setup_ap_status() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(Some("braiins-deck".to_owned()), now);
    overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
        alarms: true,
    });
    overlay.brightness.value = 70;
    overlay.ip = Some("192.168.1.42".to_owned());
    overlay.wifi_signal = Some(-52);
    overlay.ssid = Some("Braiins-WiFi".to_owned());
    overlay.on_wifi_ap(Some("Deck setup"));

    let view = overlay.view(now, &english());

    assert_eq!(view.brightness, 70);
    assert_eq!(view.hostname.as_deref(), Some("braiins-deck"));
    assert_eq!(view.ip.as_deref(), Some("192.168.1.42"));
    assert_eq!(view.wifi_signal, Some(-52));
    assert_eq!(view.ssid.as_deref(), Some("Braiins-WiFi"));
    assert_eq!(view.setup_ssid.as_deref(), Some("Deck setup"));
    assert!(view.wifi_button);
    assert_eq!(
        view.status, None,
        "an active setup AP silences the reconfigure notice"
    );
}

#[test]
fn the_compositors_product_name_reaches_the_view() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_platform_product_name("Braiins Deck");
    assert_eq!(
        overlay.view(now, &english()).product_name.as_deref(),
        Some("Braiins Deck")
    );
}

#[test]
fn a_decline_reaches_the_status_with_its_reason() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_restart_declined(RestartDeclined::Reason(DeclineReason::UpgradeInProgress));
    let english = english();
    assert_eq!(
        overlay.view(Instant::now(), &english).status,
        Some(ui::Status {
            action: ui::Action::Restart,
            phase: ui::Phase::Failed,
            reason: Some("An upgrade is in progress".to_owned()),
        })
    );
}

#[test]
fn a_shown_decline_reason_follows_a_language_switch() {
    let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/intl/profile-languages");
    let translations = bmc_intl::Translations::load(&[profile]).0;
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_restart_declined(RestartDeclined::Reason(DeclineReason::UpgradeInProgress));

    let reason = |language| {
        overlay
            .view(now, &translations.formatter(language))
            .status
            .and_then(|status| status.reason)
    };

    let english = "An upgrade is in progress";
    assert_eq!(reason(Language::EN_GB).as_deref(), Some(english));
    let chinese = reason(Language::ZH);
    assert!(
        chinese.as_deref().is_some_and(|reason| reason != english),
        "the reason under the title must not stay in the language it was declined in: {chinese:?}"
    );
}

#[test]
fn restart_wins_a_tie() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.restart.tick(true, now);
    overlay.button.tick(true, now);
    let status = overlay
        .view(now, &english())
        .status
        .expect("BUG: two holds are running");
    assert_eq!(status.action, ui::Action::Restart);
    assert_eq!(status.reason, None, "a hold carries no reason");
}

#[test]
fn night_mode_event_reflects_into_view() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    // Night mode shows only on a v2 compositor; establish one so the event
    // is not gated off by the v1 fallback.
    overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
        alarms: true,
    });
    overlay.on_night_mode(true, Some("06:30"));
    assert_eq!(
        overlay.view(now, &english()).night_mode,
        Some(NightModeView {
            active: true,
            until: Some("06:30".to_owned()),
        }),
        "the night_mode event must reflect verbatim into the view"
    );
}

#[test]
fn empty_setup_ap_ssid_does_not_enter_setup_view() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_wifi_ap(Some(""));
    assert_eq!(
        overlay.view(now, &english()).setup_ssid,
        None,
        "an empty AP SSID means setup inactive — the setup view must not show"
    );
}

#[test]
fn v1_compositor_shows_brightness_only() {
    let now = Instant::now();
    let overlay = SettingsTrayOverlay::new(None, now);
    // No capabilities event ever arrived (v1 compositor).
    let view = overlay.view(now, &english());
    assert!(view.show_brightness, "brightness is v1");
    assert!(!view.show_volume, "volume is v2-only");
    assert!(view.night_mode.is_none(), "night mode is v2-only");
    assert!(!view.show_restart, "restart is v2-only");
    assert!(
        !view.wifi_button,
        "v1 cannot say whether the board supports WiFi setup"
    );
}

#[test]
fn capabilities_decide_the_optional_controls() {
    let now = Instant::now();
    for (sound, wifi_setup) in [(false, false), (true, true)] {
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
            brightness: true,
            sound,
            wifi_setup,
            alarms: false,
        });
        let view = overlay.view(now, &english());
        assert_eq!(view.show_volume, sound);
        assert_eq!(view.wifi_button, wifi_setup);
        assert!(
            view.night_mode.is_some(),
            "night mode shows on every v2 compositor"
        );
        assert!(view.show_restart, "restart shows on every v2 compositor");
    }
}

#[test]
fn a_deck_without_wifi_setup_draws_reconfigure_unavailable() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: false,
        alarms: false,
    });
    overlay.screen = Screen::Settings(Category::Network);
    let mut frame = bmc_render::renderer::test_support::ShapingRecorder::new(1_280.0, 480.0);
    let viewport = OverlayViewport::rectangular(1_280, 480);
    let _ = overlay.render(&mut frame, viewport, &english(), FrameKind::Fresh);
    assert!(
        frame
            .paragraphs
            .iter()
            .any(|paragraph| paragraph.text == "Not available on this Deck")
    );
}

struct StaticEnv {
    snapshot: Option<Snapshot>,
}

impl Env for StaticEnv {
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
        // Mimic the prober contract: the fixed snapshot is the first
        // version, so a caller that has folded it in gets no re-read.
        if seen.is_some() {
            return None;
        }
        self.snapshot.clone().map(|snapshot| VersionedSnapshot {
            version: SnapshotVersion::FIRST,
            snapshot,
        })
    }
}

#[test]
fn tick_reflects_snapshot_into_view() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.env = Box::new(StaticEnv {
        snapshot: Some(Snapshot {
            ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
            station_ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
            station_ssid: Some("Braiins-WiFi".to_owned()),
            wifi_signal_dbm: Some(-52),
            cable_uplink: false,
        }),
    });

    let _ = overlay.tick(now);
    let view = overlay.view(now, &english());

    assert_eq!(view.ip.as_deref(), Some("192.168.1.42"));
    assert_eq!(view.ssid.as_deref(), Some("Braiins-WiFi"));
    assert_eq!(view.wifi_signal, Some(-52));
}

// The versioned read only pays off if the ~30 Hz animation ticks stop
// re-reading an unchanged snapshot, and that requires the overlay to hand
// the version it last folded in back to the source.
#[test]
fn tick_passes_folded_version_back_to_the_source() {
    struct VersionAssertEnv;
    impl Env for VersionAssertEnv {
        fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
            let Some(seen) = seen else {
                return Some(VersionedSnapshot {
                    version: SnapshotVersion::FIRST,
                    snapshot: Snapshot {
                        ipv4: None,
                        station_ipv4: None,
                        station_ssid: Some("Braiins-WiFi".to_owned()),
                        wifi_signal_dbm: None,
                        cable_uplink: false,
                    },
                });
            };
            assert_eq!(
                seen,
                SnapshotVersion::FIRST,
                "the overlay must echo the version it folded in"
            );
            None
        }
    }

    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.env = Box::new(VersionAssertEnv);

    let _ = overlay.tick(now);
    let _ = overlay.tick(now + FRAME);
}

#[test]
fn unknown_snapshot_keeps_placeholders() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.env = Box::new(StaticEnv { snapshot: None });

    let _ = overlay.tick(now);
    let view = overlay.view(now, &english());

    assert_eq!(view.ip, None);
    assert_eq!(view.ssid, None);
    assert_eq!(view.wifi_signal, None);
}

#[test]
fn signal_jitter_within_one_icon_band_does_not_dirty_content() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.ip = Some("192.168.1.42".to_owned());
    overlay.ssid = Some("Braiins-WiFi".to_owned());
    overlay.wifi_signal = Some(-52);
    overlay.env = Box::new(StaticEnv {
        snapshot: Some(Snapshot {
            ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
            station_ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
            station_ssid: Some("Braiins-WiFi".to_owned()),
            wifi_signal_dbm: Some(-57),
            cable_uplink: false,
        }),
    });
    let _ = overlay.take_content_dirty();

    let _ = overlay.tick(now);

    assert_eq!(overlay.wifi_signal, Some(-57), "retain the latest reading");
    assert!(
        !overlay.content_dirty(),
        "unchanged rendered signal band must preserve the attached content"
    );
}

#[test]
fn the_tray_speaks_the_language_it_was_handed() {
    use bmc_render::renderer::test_support::ShapingRecorder;

    let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/intl/profile-languages");
    let translations = bmc_intl::Translations::load(&[profile]).0;
    let drawn_in = |language| {
        let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
        overlay.env = Box::new(NoNetworkEnv);
        let mut recorder = ShapingRecorder::new(1_280.0, 480.0);
        let _ = overlay.render(
            &mut recorder,
            OverlayViewport::rectangular(1_280, 480),
            &translations.formatter(language),
            FrameKind::Fresh,
        );
        recorder
    };
    let english = drawn_in(Language::EN_GB);
    let english = english.drawn_texts();
    let chinese = drawn_in(Language::ZH);
    let chinese = chinese.drawn_texts();

    let settings = "Settings";
    assert!(english.contains(&settings), "{english:?}");
    assert!(
        !chinese.contains(&settings) && chinese.len() == english.len(),
        "the tray must speak the language it was handed: {chinese:?}"
    );
}

#[test]
fn an_ip_change_alone_dirties_content() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.ip = Some("192.168.1.42".to_owned());
    overlay.ssid = Some("Braiins-WiFi".to_owned());
    overlay.wifi_signal = Some(-52);
    overlay.env = Box::new(StaticEnv {
        snapshot: Some(Snapshot {
            ipv4: Some(Ipv4Addr::new(192, 168, 1, 43)),
            station_ipv4: Some(Ipv4Addr::new(192, 168, 1, 43)),
            station_ssid: Some("Braiins-WiFi".to_owned()),
            wifi_signal_dbm: Some(-52),
            cable_uplink: false,
        }),
    });
    let _ = overlay.take_content_dirty();

    let _ = overlay.tick(now);

    assert!(
        overlay.content_dirty(),
        "a new lease must repaint the compact header's IP address"
    );
}

#[test]
fn signal_crossing_into_another_icon_band_dirties_content() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.wifi_signal = Some(-52);
    overlay.env = Box::new(StaticEnv {
        snapshot: Some(Snapshot {
            ipv4: None,
            station_ipv4: None,
            station_ssid: None,
            wifi_signal_dbm: Some(-76),
            cable_uplink: false,
        }),
    });
    let _ = overlay.take_content_dirty();

    let _ = overlay.tick(now);

    assert!(
        overlay.content_dirty(),
        "a different rendered signal band must invalidate the attached content"
    );
}

#[test]
fn plugging_the_cable_in_dirties_content() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.ip = Some("10.33.50.103".to_owned());
    overlay.env = Box::new(StaticEnv {
        snapshot: Some(Snapshot {
            ipv4: Some(Ipv4Addr::new(10, 33, 50, 103)),
            station_ipv4: Some(Ipv4Addr::new(10, 33, 50, 103)),
            station_ssid: None,
            wifi_signal_dbm: None,
            cable_uplink: true,
        }),
    });
    let _ = overlay.take_content_dirty();

    let _ = overlay.tick(now);

    assert!(overlay.content_dirty(), "the row must switch to the cable");
    assert!(overlay.view(now, &english()).cable.carries_uplink);
}

#[test]
fn a_cable_that_parks_the_setup_ap_outranks_it() {
    let mut view = SettingsTrayView::resting();
    view.setup_ssid = Some("Mini-Setup".to_owned());
    assert!(matches!(wifi_view(&view), WifiView::Setup { .. }));
    view.cable.carries_uplink = true;
    assert!(matches!(wifi_view(&view), WifiView::Cable));
}

#[test]
fn a_cable_that_parks_the_setup_ap_takes_the_line_from_the_setup() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_platform_capabilities(PlatformCaps {
        wifi: true,
        cable_parks_setup_ap: true,
        ..PlatformCaps::default()
    });
    overlay.on_wifi_ap(Some("Mini-Setup"));
    overlay.cable.carries_uplink = true;

    let view = overlay.view(now, &english());
    assert!(
        matches!(wifi_view(&view), WifiView::Cable),
        "the platform's hotplug parks this board's AP once the cable is in"
    );
}

#[test]
fn an_ethernet_port_alone_keeps_the_setup_ap_on_the_line() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_platform_capabilities(PlatformCaps {
        wifi: true,
        ethernet: true,
        ..PlatformCaps::default()
    });
    overlay.on_wifi_ap(Some("Mini-Setup"));
    overlay.cable.carries_uplink = true;

    let view = overlay.view(now, &english());
    assert!(
        matches!(
            wifi_view(&view),
            WifiView::Setup {
                ap_ssid: "Mini-Setup"
            }
        ),
        "a port alone says nothing of what a cable does to the setup AP"
    );
}

#[test]
fn learning_the_cable_parks_nothing_dirties_content() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    let _ = overlay.take_content_dirty();

    overlay.on_platform_capabilities(PlatformCaps {
        wifi: true,
        ..PlatformCaps::default()
    });

    assert!(
        overlay.content_dirty(),
        "a setup the cable hid may now take the line"
    );
}

#[test]
fn a_cable_that_parks_nothing_shows_outside_a_setup() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_platform_capabilities(PlatformCaps {
        wifi: true,
        ..PlatformCaps::default()
    });
    overlay.cable.carries_uplink = true;

    let view = overlay.view(now, &english());
    assert!(
        matches!(wifi_view(&view), WifiView::Cable),
        "with no setup running, the cable carries the uplink"
    );
}

#[test]
fn a_cable_that_parks_nothing_leaves_the_setup_ap_on_the_line() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_platform_capabilities(PlatformCaps {
        wifi: true,
        ..PlatformCaps::default()
    });
    overlay.on_wifi_ap(Some("Deck setup"));
    overlay.cable.carries_uplink = true;

    let view = overlay.view(now, &english());
    assert!(
        matches!(
            wifi_view(&view),
            WifiView::Setup {
                ap_ssid: "Deck setup"
            }
        ),
        "bmc raises this board's AP, and a cable leaves it up"
    );
}
