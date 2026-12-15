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

//! Joins once set up, reconfiguration, and the fatal screens.

use super::*;

/// An operational device whose boot screens have already run.
pub(super) fn settled_overlay(ip: Option<Ipv4Addr>) -> (DeviceInfoOverlay, Prober) {
    let (mut overlay, prober) = overlay_with_prober(ip);
    overlay.on_device_state(DeviceState::Operational, true);
    assert!(!overlay.tick(t0()).visible);
    (overlay, prober)
}

#[test]
fn an_operational_join_waits_for_its_outcome_and_then_shows_the_new_address() {
    let old_ip = Ipv4Addr::new(10, 0, 0, 5);
    let new_ip = Ipv4Addr::new(192, 168, 1, 20);
    let (mut overlay, prober) = settled_overlay(Some(old_ip));

    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    let _ = overlay.tick(t0() + WAIT_FOR_IP);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting {
            link: Link::Wifi {
                ssid: Some("HomeNet".to_owned())
            }
        },
        "the address the device is leaving does not end the join"
    );

    prober.publish(Some(new_ip));
    overlay.on_setup_progress(SetupStep::WifiConnectionSuccess, "");
    let start = t0();
    assert!(matches!(overlay.screen, Screen::SetupConnected { .. }));
    let _ = overlay.tick(start + HOLD);
    assert!(matches!(
        overlay.screen,
        Screen::OpSuccess { ip, .. } if ip == new_ip
    ));
}

#[test]
fn an_operational_join_with_no_address_yet_returns_to_the_scenes() {
    let (mut overlay, _prober) = settled_overlay(None);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiConnectionSuccess, "");

    let tick = overlay.tick(t0() + HOLD);
    assert_eq!(overlay.screen, Screen::Done);
    assert!(!tick.visible);
}

#[test]
fn an_operational_join_failure_closes_on_its_own() {
    let (mut overlay, _prober) = settled_overlay(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");
    let start = t0();
    let tick = overlay.tick(start);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupError { dismissible: true }
    );
    assert!(
        tick.next_wake.is_some(),
        "the failure screen schedules its own close"
    );

    let tick = overlay.tick(start + FAILURE_VISIBLE_FOR);
    assert_eq!(overlay.screen, Screen::Done);
    assert!(!tick.visible);
}

#[test]
fn an_operational_join_failure_closes_on_touch() {
    let (mut overlay, _prober) = settled_overlay(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");

    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 0.0,
        y: 0.0,
    });
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn reconfig_success_mid_setup_returns_to_the_connect_info_in_either_order() {
    // bmc reads the lifecycle through a shell script after the join,
    // so the success event may land on either side of it.
    for success_first in [false, true] {
        let old_ip = Ipv4Addr::new(10, 0, 0, 5);
        let new_ip = Ipv4Addr::new(192, 168, 1, 20);
        let (mut overlay, prober) = overlay_with_prober(Some(old_ip));
        overlay.on_device_state(DeviceState::SetupPending, false);
        let _ = overlay.tick(t0());
        assert_eq!(
            overlay.screen,
            Screen::SetupConnectInfo {
                ip: Some(old_ip),
                dialog: SkipDialog::Closed
            }
        );

        overlay.on_device_state(DeviceState::WifiReconfiguration, false);
        overlay.on_access_point(Some(&setup_ap()));
        assert_eq!(
            overlay.view(),
            DeviceInfoView::SetupStart {
                ap: Some(setup_ap()),
                uplinks: Uplinks::WIFI_ONLY,
            },
            "success first: {success_first}"
        );
        overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
        // The join re-homes the station before either event arrives.
        prober.publish(Some(new_ip));
        if success_first {
            overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
            assert_eq!(
                eyebrow_drawn(&mut overlay),
                Some(EYEBROW_WIFI_RECONFIGURATION)
            );
            overlay.on_device_state(DeviceState::SetupPending, false);
            assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
        } else {
            overlay.on_device_state(DeviceState::SetupPending, false);
            // A poll in between self-advances the connecting screen
            // on the station address; the success still lands over it.
            let _ = overlay.tick(t0());
            overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
        }
        let start = t0();
        let tick = overlay.tick(start);
        assert!(tick.visible, "success first: {success_first}");
        assert!(
            matches!(overlay.screen, Screen::SetupConnected { .. }),
            "success first: {success_first}"
        );

        let tick = overlay.tick(start + HOLD);
        assert_eq!(
            overlay.screen,
            Screen::SetupConnectInfo {
                ip: Some(new_ip),
                dialog: SkipDialog::Closed
            },
            "success first: {success_first}"
        );
        assert!(tick.visible, "the wizard is not finished");
    }
}

#[test]
fn reconfig_resumed_from_a_reboot_mid_setup_ends_on_the_connect_info() {
    // A reboot mid-reconfiguration keeps both flags, so the device boots
    // straight into WifiReconfiguration with the overlay cold.
    let ip = Ipv4Addr::new(10, 0, 0, 5);
    let mut overlay = overlay_with_ip(Some(ip));
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    assert_eq!(overlay.screen, Screen::SetupStart);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
    overlay.on_device_state(DeviceState::SetupPending, false);

    let start = t0();
    let _ = overlay.tick(start);
    let tick = overlay.tick(start + HOLD);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        }
    );
    assert!(tick.visible);
}

#[test]
fn a_lifecycle_broadcast_after_the_hold_brings_the_wizard_back() {
    // The hold decides on the mode it has, so a broadcast slower than
    // the hold unmaps first; the scenes show until it lands.
    let ip = Ipv4Addr::new(10, 0, 0, 5);
    let mut overlay = overlay_with_ip(Some(ip));
    overlay.on_device_state(DeviceState::SetupPending, false);
    let _ = overlay.tick(t0());
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");

    let start = t0();
    let tick = overlay.tick(start + HOLD);
    assert_eq!(
        overlay.screen,
        Screen::Done,
        "the hold ran out on the stale mode"
    );
    assert!(!tick.visible);

    overlay.on_device_state(DeviceState::SetupPending, false);
    let tick = overlay.tick(start + HOLD);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        }
    );
    assert!(tick.visible);
}

#[test]
fn setup_start_never_times_out() {
    for state in [
        DeviceState::FactoryDefault,
        DeviceState::WifiReconfiguration,
    ] {
        let mut overlay = overlay_with_ip(None);
        overlay.on_device_state(state, false);
        let tick = overlay.tick(t0() + Duration::from_hours(1));
        assert_eq!(overlay.screen, Screen::SetupStart, "{state:?}");
        assert!(tick.visible, "{state:?}");
        assert_eq!(
            tick.next_wake, None,
            "{state:?}: only a setup event moves it"
        );
    }
}

#[test]
fn a_fatal_screen_mid_setup_is_sticky() {
    // Neither variant steps aside from an unfinished wizard; both wait
    // for something outside the overlay: the device restarting,
    // or the user restarting it.
    for restarting in [true, false] {
        let mut overlay = overlay_with_ip(None);
        overlay.on_device_state(DeviceState::SetupPending, false);
        overlay.on_setup_progress(SetupStep::UnexpectedError { restarting }, "");
        let tick = overlay.tick(t0() + FATAL_SCREEN_TIMEOUT + HOLD);
        assert!(matches!(overlay.screen, Screen::SetupFatal { .. }));
        assert!(tick.visible, "restarting={restarting}");
        assert_eq!(tick.next_wake, None, "restarting={restarting}");

        overlay.on_touch(TouchEvent::Down {
            id: 0,
            x: 0.0,
            y: 0.0,
        });
        assert!(
            overlay.tick(t0()).visible,
            "a touch must not dismiss an unresolved failure (restarting={restarting})"
        );
    }
}

#[test]
fn a_pending_restart_is_waited_out_even_with_scenes_behind_it() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: true }, "");
    let tick = overlay.tick(t0() + FATAL_SCREEN_TIMEOUT + HOLD);
    assert!(matches!(overlay.screen, Screen::SetupFatal { .. }));
    assert!(tick.visible, "the restart is worth waiting for");
    assert_eq!(tick.next_wake, None);
}

#[test]
fn re_entering_setup_over_a_dismissible_fatal_brings_the_screens_back() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: false }, "");

    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    assert!(matches!(overlay.screen, Screen::SetupStart));
}

#[test]
fn reconfiguring_from_setup_pending_starts_the_setup_flow() {
    // The tray button flips a SetupPending device into WifiReconfiguration.
    // Its AP is now up, so the screen telling the user about it
    // has to replace whatever the SetupPending flow had on show.
    for ip in [Some(Ipv4Addr::new(10, 0, 0, 5)), None] {
        let mut overlay = overlay_with_ip(ip);
        overlay.on_device_state(DeviceState::SetupPending, false);
        let _ = overlay.tick(t0());
        let before = overlay.screen;
        assert!(before.setup_in_progress(), "{ip:?}: {before:?}");

        overlay.on_device_state(DeviceState::WifiReconfiguration, false);
        assert_eq!(overlay.screen, Screen::SetupStart, "from {before:?}");
    }
}

#[test]
fn the_join_moving_the_lifecycle_to_setup_pending_leaves_the_flow_alone() {
    // A first boot's join clears the factory flag, so SetupPending arrives
    // around the success event; whichever comes first, the flow stays.
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiConnectionSuccess, "");

    overlay.on_device_state(DeviceState::SetupPending, false);
    assert!(matches!(overlay.screen, Screen::SetupConnected { .. }));
}

#[test]
fn a_repeated_setup_state_leaves_a_live_flow_alone() {
    // The AP watch re-broadcasts the same state once the AP is verified up.
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");

    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    assert_eq!(overlay.screen, Screen::SetupConnecting);
}

#[test]
fn a_pending_restart_survives_a_lifecycle_change() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: true }, "");

    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    assert!(matches!(
        overlay.screen,
        Screen::SetupFatal {
            restarting: true,
            ..
        }
    ));
}

#[test]
fn re_entering_setup_leaves_a_pending_restart_on_screen() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: true }, "");

    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    assert!(matches!(overlay.screen, Screen::SetupFatal { .. }));
}

#[test]
fn a_fatal_screen_over_scenes_times_out() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: false }, "");
    // After the event, so the screen's own `since` cannot be later.
    let start = t0();

    let tick = overlay.tick(start);
    assert!(tick.visible, "the user still has to read it");
    assert!(tick.next_wake.is_some(), "a timeout is armed");

    let tick = overlay.tick(start + FATAL_SCREEN_TIMEOUT);
    assert_eq!(overlay.screen, Screen::Done);
    assert!(!tick.visible, "the device goes back to its scenes");
}

#[test]
fn a_touch_dismisses_a_fatal_screen_that_has_scenes_behind_it() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: false }, "");
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 0.0,
        y: 0.0,
    });
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn the_fatal_screen_says_whether_a_restart_is_coming() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: false }, "");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupFatal {
            restarting: false,
            dismissible: true,
        }
    );

    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: true }, "");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupFatal {
            restarting: true,
            dismissible: false,
        }
    );
}

#[test]
fn the_close_glyph_never_outlives_the_touch_that_backs_it() {
    // The view's flag is what draws the X, and `on_touch` is what honours
    // it; a screen offering one that does nothing is the failure here.
    for (state, dismissible) in [
        (DeviceState::WifiReconfiguration, true),
        (DeviceState::Operational, true),
        (DeviceState::FactoryDefault, false),
        (DeviceState::SetupPending, false),
    ] {
        let mut overlay = overlay_with_ip(None);
        overlay.on_device_state(state, false);
        overlay.on_setup_progress(SetupStep::UnexpectedError { restarting: false }, "");
        assert_eq!(
            overlay.view(),
            DeviceInfoView::SetupFatal {
                restarting: false,
                dismissible,
            },
            "{state:?}"
        );

        overlay.on_touch(TouchEvent::Down {
            id: 0,
            x: 0.0,
            y: 0.0,
        });
        assert_eq!(
            overlay.screen == Screen::Done,
            dismissible,
            "the touch must agree with the glyph: {state:?}"
        );
    }
}
