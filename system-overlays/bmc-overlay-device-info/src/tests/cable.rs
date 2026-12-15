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

//! Wired boards: waiting on the cable, and an address the cable loses.

use super::*;

#[test]
fn a_wifi_less_board_asks_for_a_cable_while_the_ap_is_pending() {
    let mut overlay = wired_board(CABLE_ONLY, None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupStart {
            ap: None,
            uplinks: CABLE_ONLY,
        }
    );
}

#[test]
fn a_join_in_flight_keeps_the_wifi_wording_on_a_wired_board() {
    let mut overlay = wired_board(BOTH, None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting {
            link: Link::Wifi {
                ssid: Some("HomeNet".to_owned())
            }
        }
    );
}

#[test]
fn a_wired_board_with_no_station_configured_waits_on_its_cable() {
    let mut overlay = wired_board(BOTH, None);
    overlay.on_device_state(DeviceState::SetupPending, false);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting { link: Link::Cable }
    );
}

/// A wired board mid-setup, its connect-info address on screen.
fn wired_connect_info(uplinks: Uplinks, ip: Ipv4Addr) -> (DeviceInfoOverlay, Prober) {
    let (mut overlay, prober) = overlay_with_prober(Some(ip));
    overlay.on_platform_capabilities(platform_with(uplinks));
    overlay.on_device_state(DeviceState::SetupPending, false);
    // The lifecycle only opens the connect progress; the tick that reads
    // the address is what moves the screen on to the connect info.
    let _ = overlay.tick(t0());
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        }
    );
    (overlay, prober)
}

#[test]
fn a_wired_board_drops_a_connect_info_address_the_cable_lost() {
    let ip = Ipv4Addr::new(10, 33, 50, 103);
    let (mut overlay, prober) = wired_connect_info(BOTH, ip);
    let start = t0();

    prober.publish(None);
    let _ = overlay.tick(start + POLL);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        },
        "a blip keeps the address"
    );

    let _ = overlay.tick(start + POLL + ADDRESS_LOSS_GRACE);
    assert_eq!(overlay.screen, Screen::SetupConnecting);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting { link: Link::Cable }
    );

    prober.publish(Some(ip));
    let _ = overlay.tick(start + POLL + ADDRESS_LOSS_GRACE + POLL);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        },
        "the cable going back in brings the address back"
    );
}

#[test]
fn a_loss_before_the_lifecycle_advances_waits_for_it() {
    let ip = Ipv4Addr::new(10, 33, 50, 103);
    let (mut overlay, prober) = overlay_with_prober(Some(ip));
    overlay.on_platform_capabilities(platform_with(BOTH));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.screen = Screen::SetupConnectInfo {
        ip: Some(ip),
        dialog: SkipDialog::Closed,
    };
    let start = t0();

    prober.publish(None);
    let _ = overlay.tick(start);
    let _ = overlay.tick(start + ADDRESS_LOSS_GRACE + POLL);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        },
        "in AP mode nothing would move the screen off the connect progress"
    );

    overlay.on_device_state(DeviceState::SetupPending, false);
    let advanced = start + ADDRESS_LOSS_GRACE + 2 * POLL;
    let _ = overlay.tick(advanced);
    let _ = overlay.tick(advanced + ADDRESS_LOSS_GRACE);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnecting,
        "the grace counts from the lifecycle advancing"
    );
}

#[test]
fn a_loss_shorter_than_the_grace_starts_the_count_over() {
    let ip = Ipv4Addr::new(10, 33, 50, 103);
    let (mut overlay, prober) = wired_connect_info(BOTH, ip);
    let start = t0();
    let half = ADDRESS_LOSS_GRACE / 2;

    prober.publish(None);
    let _ = overlay.tick(start);
    prober.publish(Some(ip));
    let _ = overlay.tick(start + half);
    prober.publish(None);
    let _ = overlay.tick(start + half + POLL);
    let _ = overlay.tick(start + half + POLL + half);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        },
        "two short losses do not add up to one long one"
    );
}

#[test]
fn the_deck_keeps_its_connect_info_address_through_a_loss() {
    let ip = Ipv4Addr::new(10, 0, 0, 5);
    let (mut overlay, prober) = wired_connect_info(Uplinks::WIFI_ONLY, ip);
    prober.publish(None);
    // The first tick past the loss only starts the grace; the second is
    // what would drop the address, so both are needed to prove it holds.
    let start = t0() + POLL;
    let _ = overlay.tick(start);
    let _ = overlay.tick(start + ADDRESS_LOSS_GRACE);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        }
    );
}

#[test]
fn a_board_with_a_port_keeps_an_address_its_wifi_join_produced() {
    let ip = Ipv4Addr::new(10, 33, 50, 103);
    let (mut overlay, prober) = overlay_with_prober(None);
    overlay.on_platform_capabilities(platform_with(BOTH));
    prober.publish_joined(Some(ip), "HomeNet");
    overlay.on_device_state(DeviceState::SetupPending, false);
    let _ = overlay.tick(t0());
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        }
    );

    prober.publish_joined(None, "HomeNet");
    let start = t0() + POLL;
    let _ = overlay.tick(start);
    let _ = overlay.tick(start + ADDRESS_LOSS_GRACE);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        },
        "the port is not the cable: a station that drops out comes back with the same address"
    );
}

#[test]
fn the_button_reports_no_network_on_an_unplugged_wired_board() {
    let mut overlay = dismissed_operational(None);
    overlay.on_platform_capabilities(platform_with(CABLE_ONLY));
    overlay.on_report_ip();
    let _ = overlay.tick(t0());
    assert_eq!(overlay.view(), DeviceInfoView::Failed { link: Link::Cable });
}

#[test]
fn skipping_wifi_forgets_a_join_that_was_tried_first() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::SwitchingUplink, "");
    assert_eq!(overlay.target_ssid, None);
}

#[test]
fn skipping_wifi_over_a_cable_lands_on_the_connect_info() {
    let ip = Ipv4Addr::new(10, 33, 50, 103);
    let mut overlay = overlay_with_ip(Some(ip));
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::SwitchingUplink, "");
    overlay.on_device_state(DeviceState::SetupPending, false);
    let _ = overlay.tick(t0());
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(ip),
            dialog: SkipDialog::Closed
        },
        "the cable's address is already there, so the connect progress does not hold"
    );
}
