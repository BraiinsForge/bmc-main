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

//! The boot and connect flow, from the first device state to the address.

use super::*;

#[test]
fn hidden_until_the_first_device_state() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    let tick = overlay.tick(t0());
    assert!(!tick.visible);
    assert_eq!(tick.next_wake, None);
}

#[test]
fn operational_runs_the_connect_flow() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, false);
    let start = t0();
    let tick = overlay.tick(start);
    assert!(tick.visible);
    assert!(matches!(overlay.screen, Screen::OpSuccess { .. }));

    let tick2 = overlay.tick(start + SUCCESS_VISIBLE_FOR + POLL);
    assert!(!tick2.visible);
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn a_language_change_redraws_once_and_the_same_language_again_does_not() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, false);
    let start = t0();
    assert!(overlay.tick(start).wants_render);
    assert!(
        !overlay.tick(start + POLL).wants_render,
        "nothing changed, so nothing to draw"
    );

    overlay.on_language(Some(Language::ZH));
    assert!(
        overlay.tick(start + POLL).wants_render,
        "a new language is new content"
    );
    overlay.on_language(Some(Language::ZH));
    assert!(
        !overlay.tick(start + POLL).wants_render,
        "the language already shown is not a change"
    );
}

#[test]
fn a_resumed_bind_does_not_replay_the_boot_flow() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, true);
    assert_eq!(overlay.screen, Screen::Hidden);
    let tick = overlay.tick(t0());
    assert!(!tick.visible);
    assert_eq!(tick.next_wake, None);
}

#[test]
fn a_resumed_bind_does_not_replay_the_upgrade_screen() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    overlay.on_device_state(DeviceState::Operational, true);
    assert_eq!(overlay.screen, Screen::Hidden);
}

#[test]
fn a_resumed_bind_still_enters_the_setup_flow() {
    // Unlike the boot sequence, these reflect a standing condition:
    // the device really is waiting in setup right now.
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, true);
    assert!(matches!(overlay.screen, Screen::SetupStart));

    let mut pending = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    pending.on_device_state(DeviceState::SetupPending, true);
    let _ = pending.tick(t0());
    assert_eq!(
        pending.screen,
        Screen::SetupConnectInfo {
            ip: Some(Ipv4Addr::new(10, 0, 0, 5)),
            dialog: SkipDialog::Closed,
        },
        "the setup connect-info must come back for a restarted overlay"
    );
}

#[test]
fn operational_without_ip_fails_after_deadline() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::Operational, false);
    let start = t0();
    let _ = overlay.tick(start);
    let _ = overlay.tick(start + WAIT_FOR_IP);
    assert!(matches!(overlay.screen, Screen::OpFailed { .. }));
}

#[test]
fn factory_default_shows_setup_start_and_ignores_touch() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));
    let tick = overlay.tick(t0());
    assert!(tick.visible);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupStart {
            ap: Some(setup_ap()),
            uplinks: Uplinks::WIFI_ONLY,
        }
    );

    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 0.0,
        y: 0.0,
    });
    assert!(overlay.tick(t0()).visible, "setup screens ignore touch");
}

#[test]
fn first_boot_success_walks_to_connect_info() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(overlay.screen, Screen::SetupConnecting);

    overlay.on_setup_progress(SetupStep::WifiConnectionSuccess, "");
    let start = t0();
    let _ = overlay.tick(start + HOLD);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(Ipv4Addr::new(10, 0, 0, 5)),
            dialog: SkipDialog::Closed,
        }
    );
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnectInfo {
            ip: Some(Ipv4Addr::new(10, 0, 0, 5)),
            link: Link::Wifi {
                ssid: Some("HomeNet".to_owned())
            },
            skip: SetupSkip::Unavailable,
        }
    );

    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    let _ = overlay.tick(start + HOLD + HOLD);
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn a_join_target_never_reaches_the_operational_screens() {
    // The target belongs to the setup flow. The operational screens name
    // the network the device is configured for, which is the prober's.
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting {
            link: Link::Wifi {
                ssid: Some("HomeNet".to_owned())
            }
        }
    );

    overlay.screen = Screen::OpConnecting { since: t0() };
    assert_eq!(
        overlay.view(),
        DeviceInfoView::Connecting {
            link: Link::Wifi { ssid: None }
        },
        "the stale target must not survive into the connect screen"
    );
}

#[test]
fn ap_mode_connecting_does_not_self_advance_on_ip() {
    // In AP mode the join outcome must come from bmc's setup event;
    // a station address appearing early must not skip ahead.
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    let _ = overlay.tick(t0());
    assert_eq!(overlay.screen, Screen::SetupConnecting);
}

#[test]
fn skipping_wifi_shows_the_switchover_until_the_lifecycle_advances() {
    // Ethernet skip: the switching event raises the switchover screen the
    // moment the user skips, and only the lifecycle advance moves it on.
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    assert_eq!(overlay.screen, Screen::SetupStart);

    overlay.on_setup_progress(SetupStep::SwitchingUplink, "");
    assert_eq!(overlay.screen, Screen::SetupSwitching);
    assert_eq!(overlay.view(), DeviceInfoView::TurningApOff);

    // No timer moves it: the teardown can take as long as it takes.
    let _ = overlay.tick(t0() + HOLD + HOLD);
    assert_eq!(overlay.screen, Screen::SetupSwitching);

    overlay.on_device_state(DeviceState::SetupPending, false);
    let _ = overlay.tick(t0());
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(Ipv4Addr::new(10, 0, 0, 5)),
            dialog: SkipDialog::Closed,
        }
    );
}

#[test]
fn skipping_wifi_without_the_event_still_leaves_the_ap_screen() {
    // A lifecycle advance with no setup event (e.g. an overlay restarted
    // mid-teardown that missed the replay) must still leave the stale AP
    // screen for the connect flow.
    let mut overlay = DeviceInfoOverlay::default();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    assert_eq!(overlay.screen, Screen::SetupStart);
    overlay.on_device_state(DeviceState::SetupPending, false);
    assert_eq!(overlay.screen, Screen::SetupConnecting);
}

#[test]
fn setup_pending_advances_to_connect_info_on_ip() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::SetupPending, false);
    let _ = overlay.tick(t0());
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(Ipv4Addr::new(10, 0, 0, 5)),
            dialog: SkipDialog::Closed,
        }
    );
}

#[test]
fn connection_failure_returns_to_setup_start_once_the_ap_is_back() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");

    let _ = overlay.tick(t0() + HOLD + HOLD);
    assert!(
        matches!(overlay.screen, Screen::SetupError { .. }),
        "no timer moves the failure screen; the AP may still be down"
    );
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupError { dismissible: false }
    );

    overlay.on_access_point(Some(&AccessPoint {
        ssid: "Deck setup".to_owned(),
        setup_url: "http://10.0.0.21/".to_owned(),
    }));
    assert_eq!(overlay.screen, Screen::SetupStart);
}

#[test]
fn reconfig_success_shows_where_the_device_is_reached_now() {
    let new_ip = Ipv4Addr::new(192, 168, 1, 20);
    let (mut overlay, prober) = overlay_with_prober(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    // Reconfiguration exits AP mode before the success event arrives.
    overlay.on_device_state(DeviceState::Operational, false);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnecting,
        "flow survives the lifecycle flip"
    );

    prober.publish(Some(new_ip));
    overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
    let start = t0();
    let _ = overlay.tick(start + HOLD);
    assert!(matches!(
        overlay.screen,
        Screen::OpSuccess { ip, .. } if ip == new_ip
    ));

    let tick = overlay.tick(start + HOLD + SUCCESS_VISIBLE_FOR);
    assert_eq!(overlay.screen, Screen::Done);
    assert!(!tick.visible);
}
