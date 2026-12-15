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

//! Which setup a flow's screens name: the initial setup or a reconfiguration.

use super::*;

pub(super) const EYEBROW_FIRST_BOOT: &str = "Initial Setup";
pub(super) const EYEBROW_WIFI_RECONFIGURATION: &str = "Reconfigure Wi-Fi";

/// The eyebrow the screen on show draws, if any.
pub(super) fn eyebrow_drawn(overlay: &mut DeviceInfoOverlay) -> Option<&'static str> {
    let mut recorder = recorder_for(PANEL);
    let _ = overlay.render(&mut recorder, PANEL, &english(), FrameKind::Fresh);
    let texts = recorder.drawn_texts();
    [EYEBROW_FIRST_BOOT, EYEBROW_WIFI_RECONFIGURATION]
        .into_iter()
        .find(|eyebrow| texts.contains(eyebrow))
}

#[test]
fn a_reconfiguration_is_named_as_one_through_its_flip_to_operational() {
    let (mut overlay, prober) = overlay_with_prober(None);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );

    // In bmc's order: the lifecycle leaves the reconfiguration before its success.
    overlay.on_device_state(DeviceState::Operational, false);
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );
    prober.publish(Some(Ipv4Addr::new(192, 168, 1, 20)));
    overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );
}

#[test]
fn a_reconfiguration_begun_mid_setup_hands_back_to_the_initial_setup() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );

    // In bmc's order: leaving the reconfiguration lands the unfinished device on SetupPending,
    // whose screens are the wizard's again, as on the cable path.
    overlay.on_device_state(DeviceState::SetupPending, false);
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
    overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));

    // No address yet, so the wizard's connect screen draws its connect progress.
    let _ = overlay.tick(t0() + HOLD);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: None,
            dialog: SkipDialog::Closed
        }
    );
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
}

#[test]
fn a_reconfiguration_begun_mid_setup_that_skips_to_the_cable_hands_back_to_the_initial_setup() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::SwitchingUplink, "");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );

    overlay.on_device_state(DeviceState::SetupPending, false);
    assert_eq!(overlay.screen, Screen::SetupConnecting);
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
}

#[test]
fn a_first_boot_ready_handled_after_its_operational_is_named_the_initial_setup() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_device_state(DeviceState::SetupPending, false);
    // Both drained in one frame, and the runner applies the lifecycle before the step.
    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert!(matches!(overlay.screen, Screen::SetupCompleted { .. }));
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
}

#[test]
fn a_first_boot_is_named_the_initial_setup_through_its_last_screen() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));

    // In bmc's order: the setup's success comes before
    // the lifecycle's Operational, with a frame between them.
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
    overlay.on_device_state(DeviceState::Operational, false);
    assert!(matches!(overlay.screen, Screen::SetupCompleted { .. }));
    assert_eq!(eyebrow_drawn(&mut overlay), Some(EYEBROW_FIRST_BOOT));
}

#[test]
fn a_join_asked_for_in_the_settings_is_named_a_reconfiguration() {
    let (mut overlay, _prober) = settled_overlay(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );
    overlay.on_setup_progress(SetupStep::WifiConnectionSuccess, "");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );
}

#[test]
fn a_join_asked_for_in_the_settings_that_fails_is_named_a_reconfiguration() {
    let (mut overlay, _prober) = settled_overlay(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");
    assert!(matches!(overlay.screen, Screen::SetupError { .. }));
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );
}

/// The flow named on Operational is a reconfiguration's,
/// which a plain boot's screens must never show.
#[test]
fn an_operational_boot_draws_no_eyebrow() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::Operational, false);
    assert!(matches!(overlay.screen, Screen::OpConnecting { .. }));
    assert_eq!(eyebrow_drawn(&mut overlay), None);
    let _ = overlay.tick(t0());
    assert!(matches!(overlay.screen, Screen::OpSuccess { .. }));
    assert_eq!(eyebrow_drawn(&mut overlay), None);

    let mut upgraded = overlay_with_ip(None);
    upgraded.on_upgrade_state(succeeded(UpgradeKind::Firmware, Duration::from_secs(3)));
    upgraded.on_device_state(DeviceState::Operational, false);
    assert!(matches!(upgraded.screen, Screen::OpUpgraded { .. }));
    assert_eq!(eyebrow_drawn(&mut upgraded), None);
}

#[test]
fn a_set_up_device_skipping_wifi_while_redoing_it_leaves_the_switchover() {
    let (mut overlay, _prober) = settled_overlay(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::SwitchingUplink, "");
    assert_eq!(overlay.screen, Screen::SetupSwitching);

    // Skipping clears only the reconfiguration, so the lifecycle lands on Operational.
    overlay.on_device_state(DeviceState::Operational, false);
    let _ = overlay.tick(t0());
    assert!(matches!(overlay.screen, Screen::OpConnecting { .. }));
}

#[test]
fn a_join_asked_for_while_the_first_boot_says_ready_is_named_a_reconfiguration() {
    let mut overlay = overlay_with_ip(Some(Ipv4Addr::new(10, 0, 0, 5)));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    overlay.on_device_state(DeviceState::Operational, false);
    assert!(matches!(overlay.screen, Screen::SetupCompleted { .. }));

    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(
        eyebrow_drawn(&mut overlay),
        Some(EYEBROW_WIFI_RECONFIGURATION)
    );
}
