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

//! The screens after an upgrade, and an address the probe loses.

use super::*;

#[test]
fn package_upgrade_success_skips_the_connect_screen() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_upgrade_state(succeeded(UpgradeKind::Packages, Duration::from_secs(3)));
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn upgrade_clear_does_not_start_or_restart_the_boot_sequence() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, true);
    assert_eq!(overlay.screen, Screen::Hidden);

    overlay.on_upgrade_cleared();

    assert_eq!(overlay.screen, Screen::Hidden);
    assert_eq!(overlay.post_upgrade, None);

    let mut active = overlay_with_ip(None);
    active.on_device_state(DeviceState::Operational, false);
    active.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    assert!(matches!(active.screen, Screen::OpUpgraded { .. }));
    let screen = active.screen;

    active.on_upgrade_cleared();

    assert_eq!(active.screen, screen);
    assert_eq!(active.post_upgrade, Some(UpgradeKind::Firmware));
}

#[test]
fn firmware_upgrade_success_opens_the_flow_and_hands_over_to_connecting() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    assert!(matches!(overlay.screen, Screen::OpUpgraded { .. }));
    let start = t0();
    let tick = overlay.tick(start);
    assert!(tick.visible);
    assert_eq!(overlay.view(), DeviceInfoView::UpgradeSuccess);

    let _ = overlay.tick(start + HOLD);
    assert!(matches!(overlay.screen, Screen::OpConnecting { .. }));
}

#[test]
fn a_success_snapshot_before_the_lifecycle_still_opens_the_flow() {
    // The compositor replays `deck_upgrade_v1` before `deck_device_info_v1`,
    // so this is the ordering a post-upgrade boot actually sees.
    let mut overlay = overlay_with_ip(None);
    overlay.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    assert_eq!(overlay.screen, Screen::Hidden, "no flow to show it in yet");

    overlay.on_device_state(DeviceState::Operational, false);
    assert!(matches!(overlay.screen, Screen::OpUpgraded { .. }));
}

#[test]
fn a_package_success_before_the_lifecycle_still_skips_the_flow() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_upgrade_state(succeeded(UpgradeKind::Packages, Duration::from_secs(3)));
    overlay.on_device_state(DeviceState::Operational, false);
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn touch_skips_the_success_screen_into_the_connect_flow() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    let _ = overlay.tick(t0());

    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 0.0,
        y: 0.0,
    });
    assert!(matches!(overlay.screen, Screen::OpConnecting { .. }));
    let tick = overlay.tick(t0());
    assert!(tick.visible, "the flow continues rather than handing off");
    assert!(
        tick.wants_render,
        "the connect screen must replace the success screen"
    );
}

#[test]
fn upgrade_snapshots_leave_the_setup_flow_alone() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_upgrade_state(succeeded(UpgradeKind::Packages, Duration::from_secs(3)));
    assert!(
        matches!(overlay.screen, Screen::SetupStart),
        "a package restart must not skip the setup screens"
    );
}

#[test]
fn a_late_upgrade_cannot_resurrect_a_dismissed_flow() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, false);
    let start = t0();
    let _ = overlay.tick(start);
    let _ = overlay.tick(start + SUCCESS_VISIBLE_FOR);
    assert_eq!(overlay.screen, Screen::Done);

    overlay.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    assert_eq!(overlay.screen, Screen::Done);
}

#[test]
fn setup_connect_info_keeps_its_address_through_a_probe_loss() {
    let shown = Ipv4Addr::new(10, 0, 0, 5);
    let (next, changed) = step(
        Screen::SetupConnectInfo {
            ip: Some(shown),
            dialog: SkipDialog::Closed,
        },
        Mode::SetupPending,
        t0(),
        None,
    );
    assert_eq!(
        next,
        Screen::SetupConnectInfo {
            ip: Some(shown),
            dialog: SkipDialog::Closed
        },
        "the QR must stay up: the user needs it to finish the wizard"
    );
    assert!(!changed);
}

#[test]
fn setup_connect_info_picks_up_a_late_address() {
    let ip = Ipv4Addr::new(10, 0, 0, 5);
    let (next, changed) = step(
        Screen::SetupConnectInfo {
            ip: None,
            dialog: SkipDialog::Closed,
        },
        Mode::SetupPending,
        t0(),
        Some(ip),
    );
    assert_eq!(
        next,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        }
    );
    assert!(changed);
}

#[test]
fn op_success_keeps_last_ip_through_transient_probe_loss() {
    let start = t0();
    let shown = Ipv4Addr::new(10, 0, 0, 5);
    let (next, changed) = step(
        Screen::OpSuccess {
            since: start,
            ip: shown,
        },
        Mode::Operational,
        start + POLL,
        None,
    );
    assert_eq!(
        next,
        Screen::OpSuccess {
            since: start,
            ip: shown
        }
    );
    assert!(!changed);
}

#[test]
fn op_touch_dismisses_immediately() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::Operational, false);
    let _ = overlay.tick(t0());
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 0.0,
        y: 0.0,
    });
    let tick = overlay.tick(t0());
    assert!(!tick.visible);
    assert_eq!(tick.next_wake, None);
}
