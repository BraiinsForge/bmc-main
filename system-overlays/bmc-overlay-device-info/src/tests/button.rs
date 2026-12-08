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

//! The device's button asking for the address.

use super::*;

/// A device sitting on its scenes, its boot sequence long spent.
pub(super) fn dismissed_operational(ip: Option<Ipv4Addr>) -> DeviceInfoOverlay {
    let mut overlay = overlay_with_ip(ip);
    overlay.on_device_state(DeviceState::Operational, true);
    let _ = overlay.tick(t0());
    assert_eq!(overlay.screen, Screen::Hidden);
    overlay
}

#[test]
fn the_button_brings_the_address_back_after_the_boot_flow_is_spent() {
    let ip = Ipv4Addr::new(10, 0, 0, 5);
    let mut overlay = dismissed_operational(Some(ip));

    overlay.on_report_ip();
    let start = t0();
    let tick = overlay.tick(start);

    assert!(tick.visible);
    assert_eq!(overlay.view(), DeviceInfoView::Success { ip });
    assert!(
        !overlay.tick(start + SUCCESS_VISIBLE_FOR + POLL).visible,
        "the screen must hand back to the scenes on its own timer"
    );
}

#[test]
fn the_button_answers_with_the_failure_screen_when_there_is_no_address() {
    let mut overlay = dismissed_operational(None);

    overlay.on_report_ip();
    let _ = overlay.tick(t0());

    assert_eq!(
        overlay.view(),
        DeviceInfoView::Failed {
            link: Link::Wifi { ssid: None }
        }
    );
}

#[test]
fn the_button_shows_the_address_that_changed_while_the_screen_was_away() {
    let (mut overlay, prober) = overlay_with_prober(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, true);
    let _ = overlay.tick(t0());
    assert_eq!(overlay.screen, Screen::Hidden);
    let renewed = Ipv4Addr::new(10, 0, 0, 7);
    prober.publish(Some(renewed));

    overlay.on_report_ip();

    assert!(matches!(overlay.screen, Screen::OpSuccess { ip, .. } if ip == renewed));
}

#[test]
fn the_button_leaves_a_boot_still_waiting_for_its_address_alone() {
    let (mut overlay, prober) = overlay_with_prober(None);
    overlay.on_device_state(DeviceState::Operational, false);
    let start = t0();
    let _ = overlay.tick(start);
    assert!(matches!(overlay.screen, Screen::OpConnecting { .. }));

    overlay.on_report_ip();

    assert!(
        matches!(overlay.screen, Screen::OpConnecting { .. }),
        "a press before the lease must not end the wait with a failure screen"
    );
    let ip = Ipv4Addr::new(10, 0, 0, 5);
    prober.publish(Some(ip));
    let _ = overlay.tick(start + POLL);
    assert_eq!(overlay.view(), DeviceInfoView::Success { ip });
}

#[test]
fn the_button_leaves_the_post_upgrade_screen_alone() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    overlay.on_device_state(DeviceState::Operational, false);
    assert!(matches!(overlay.screen, Screen::OpUpgraded { .. }));

    overlay.on_report_ip();

    assert!(matches!(overlay.screen, Screen::OpUpgraded { .. }));
}

#[test]
fn the_button_leaves_a_setup_flow_alone() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));

    overlay.on_report_ip();

    assert_eq!(
        overlay.screen,
        Screen::SetupStart,
        "a device mid-setup stays in the wizard"
    );
}

/// A reconfiguration that died after the lifecycle already went operational.
fn fatal_over_scenes(restarting: bool) -> DeviceInfoOverlay {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_setup_progress(SetupStep::UnexpectedError { restarting }, "");
    assert!(matches!(overlay.screen, Screen::SetupFatal { .. }));
    overlay
}

#[test]
fn the_button_sends_a_dismissible_fatal_away_like_a_touch_would() {
    let mut overlay = fatal_over_scenes(false);
    assert!(
        overlay.failure_dismissible(),
        "the screen draws the close glyph"
    );

    overlay.on_report_ip();

    assert_eq!(
        overlay.view(),
        DeviceInfoView::Success {
            ip: Ipv4Addr::new(10, 0, 0, 5)
        }
    );
}

#[test]
fn the_button_leaves_a_pending_restart_on_screen() {
    let mut overlay = fatal_over_scenes(true);
    assert!(
        !overlay.failure_dismissible(),
        "the screen draws no close glyph"
    );

    overlay.on_report_ip();

    assert!(matches!(
        overlay.screen,
        Screen::SetupFatal {
            restarting: true,
            ..
        }
    ));
}

#[test]
fn the_button_does_nothing_before_the_lifecycle_is_known() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));

    overlay.on_report_ip();

    assert_eq!(overlay.screen, Screen::Hidden);
}
