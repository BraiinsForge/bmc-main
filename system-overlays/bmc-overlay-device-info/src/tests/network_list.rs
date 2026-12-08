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

//! The network list: when it shows, its scans, taps on it, its pages,
//! Refresh, and the two ways of setting up.

use super::*;

#[test]
fn a_board_confirmed_to_have_wifi_opens_its_setup_on_the_network_list() {
    for state in [
        DeviceState::FactoryDefault,
        DeviceState::WifiReconfiguration,
    ] {
        let mut overlay = wifi_only_board();
        overlay.on_device_state(state, false);
        assert!(shown_list(&overlay).is_some(), "{state:?}");
    }
}

#[test]
fn the_setup_keeps_its_first_screen_until_the_board_is_confirmed() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_wifi_setup_offered();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupStart {
            ap: None,
            uplinks: Uplinks::WIFI_ONLY,
        },
        "the uplinks assumed before the compositor reports them are no evidence"
    );
}

#[test]
fn a_confirmed_board_keeps_its_first_setup_screen_until_the_compositor_offers_the_setup() {
    let mut overlay = wired_board(Uplinks::WIFI_ONLY, None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    assert!(shown_list(&overlay).is_none(), "no protocol yet");
    overlay.dirty = false;
    overlay.on_wifi_setup_offered();
    assert!(shown_list(&overlay).is_some());
    assert!(overlay.dirty, "the screen changes to the list");
}

#[test]
fn a_setup_client_alone_does_not_offer_the_setup() {
    let mut overlay = wired_board(Uplinks::WIFI_ONLY, None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_wifi_setup_client(false);
    assert!(
        shown_list(&overlay).is_none(),
        "only the bound protocol says the screen can join"
    );
}

#[test]
fn a_board_without_wifi_keeps_its_first_setup_screen() {
    let mut overlay = wired_board(CABLE_ONLY, None);
    overlay.on_wifi_setup_offered();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    assert!(shown_list(&overlay).is_none());
}

#[test]
fn a_scan_reaches_the_list_only_once_it_finishes() {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_wifi_network(&entry(1, "HomeNet"));
    let (mid_scan, _) = shown_list(&overlay).expect("BUG: the list is the screen");
    assert!(mid_scan.is_empty(), "drawn mid-scan: {mid_scan:?}");

    overlay.dirty = false;
    overlay.on_wifi_scan_done();
    let (finished, _) = shown_list(&overlay).expect("BUG: the list is the screen");
    assert_eq!(
        finished,
        wifi_list::WifiList::new([entry(1, "HomeNet")], None)
    );
    assert!(overlay.dirty, "a new list is new content");
}

#[test]
fn a_scan_half_heard_before_a_new_flow_stays_out_of_its_list() {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_wifi_network(&entry(1, "OldNet"));
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);

    overlay.on_wifi_network(&entry(2, "HomeNet"));
    overlay.on_wifi_scan_done();

    let (list, _) = shown_list(&overlay).expect("BUG: the list is the screen");
    assert_eq!(list, wifi_list::WifiList::new([entry(2, "HomeNet")], None));
}

#[test]
fn the_shown_list_scans_again_every_ten_seconds_and_wakes_for_it() {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    let start = t0();
    let first = overlay.tick(start);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan]
    );
    assert_eq!(first.next_wake, Some(start + Duration::from_secs(10)));
    overlay.on_wifi_scan_done();

    overlay.tick(start + Duration::from_secs(9));
    assert_eq!(overlay.drain_wifi_setup_requests(), []);
    overlay.tick(start + Duration::from_secs(10));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan]
    );

    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    let hidden = overlay.tick(start + Duration::from_secs(30));
    assert_eq!(overlay.drain_wifi_setup_requests(), [], "no list, no scans");
    assert_eq!(
        hidden.next_wake, None,
        "a factory-default join waits on its outcome, and a hidden list wakes for no scan"
    );
}

#[test]
fn the_list_asks_for_one_scan_each_time_it_comes_up() {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    let scans_after_tick = |overlay: &mut DeviceInfoOverlay| {
        overlay.tick(t0());
        overlay.drain_wifi_setup_requests()
    };
    assert_eq!(scans_after_tick(&mut overlay), [WifiSetupRequest::Scan]);
    overlay.on_wifi_scan_done();
    assert_eq!(
        scans_after_tick(&mut overlay),
        [],
        "asked once while it stays up"
    );

    // A failed join, then the returning AP brings the list back.
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    assert_eq!(scans_after_tick(&mut overlay), []);
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");
    overlay.on_access_point(Some(&setup_ap()));
    assert!(
        shown_list(&overlay).is_some(),
        "the failure returns to the list"
    );
    assert_eq!(scans_after_tick(&mut overlay), [WifiSetupRequest::Scan]);
}

#[test]
fn a_client_joining_the_setup_network_reaches_the_list() {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));
    overlay.dirty = false;
    overlay.on_wifi_setup_client(true);
    let (_, ways) = shown_list(&overlay).expect("BUG: the list is the screen");
    assert_eq!(
        ways,
        SetupWays::Both {
            browser: BrowserSetup::Wizard {
                url: setup_ap().setup_url
            },
            shown: SetupMode::OnDevice,
        },
        "a client joining leaves the switch where the owner put it"
    );
    assert!(overlay.dirty, "the browser's way changes");
}

/// A first setup showing `entries`, its opening scan request already drained.
pub(super) fn list_showing(entries: &[WifiScanEntry]) -> DeviceInfoOverlay {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_access_point(Some(&setup_ap()));
    overlay.tick(t0());
    let _ = overlay.drain_wifi_setup_requests();
    for entry in entries {
        overlay.on_wifi_network(entry);
    }
    overlay.on_wifi_scan_done();
    overlay
}

pub(super) fn open(id: u32, ssid: &str) -> WifiScanEntry {
    WifiScanEntry {
        secured: false,
        ..entry(id, ssid)
    }
}

/// Where a fresh render lays out the list's `target`.
pub(super) fn list_target(overlay: &mut DeviceInfoOverlay, target: &ui::ListKey) -> (f64, f64) {
    list_target_on(overlay, PANEL, target)
}

pub(super) fn list_target_on(
    overlay: &mut DeviceInfoOverlay,
    panel: OverlayViewport,
    target: &ui::ListKey,
) -> (f64, f64) {
    let _ = overlay.render(
        &mut recorder_for(panel),
        panel,
        &english(),
        FrameKind::Fresh,
    );
    let rect = overlay
        .render_state
        .element_bounds(&target.key())
        .unwrap_or_else(|| panic!("{target:?} is not on screen"));
    let (x, y) = rect.centre();
    (f64::from(x), f64::from(y))
}

#[test]
fn a_tap_on_an_open_network_asks_to_join_it() {
    let mut overlay = list_showing(&[entry(1, "HomeNet"), open(2, "Cafe Guest")]);
    let cafe = list_target(&mut overlay, &ui::ListKey::network(&open(2, "Cafe Guest")));
    let _ = tap_drawing_the_press(&mut overlay, cafe);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Connect {
            ticket: WifiJoinTicket(0),
            id: bmc_system_overlay::WifiNetworkId::new(2),
            password: None
        }]
    );
}

#[test]
fn a_tap_on_the_next_arrow_turns_the_list_a_page() {
    let names = ["A", "B", "C", "D", "E", "F"];
    let entries: Vec<_> = (0..).zip(names).map(|(id, ssid)| entry(id, ssid)).collect();
    let mut overlay = list_showing(&entries);
    let next = list_target(&mut overlay, &ui::ListKey::Arrow(ui::Arrow::Next));
    assert_eq!(
        tap(&mut overlay, next).next,
        NextFrame::Rebuild,
        "the turned page is drawn on the next frame"
    );
    let DeviceInfoView::ChooseWifi { page, .. } = overlay.view() else {
        panic!("BUG: the list is the screen");
    };
    assert_eq!(page, 1);
}

#[test]
fn a_list_that_shrank_under_its_page_stays_on_the_page_it_showed() {
    let names = ["A", "B", "C", "D", "E", "F"];
    let entries: Vec<_> = (0..).zip(names).map(|(id, ssid)| entry(id, ssid)).collect();
    let mut overlay = list_showing(&entries);
    let next = list_target(&mut overlay, &ui::ListKey::Arrow(ui::Arrow::Next));
    let _ = tap(&mut overlay, next);
    overlay.on_wifi_network(&entries[0]);
    overlay.on_wifi_scan_done();
    let _ = list_target(&mut overlay, &ui::ListKey::Refresh);

    for entry in &entries {
        overlay.on_wifi_network(entry);
    }
    overlay.on_wifi_scan_done();

    let DeviceInfoView::ChooseWifi { page, .. } = overlay.view() else {
        panic!("BUG: the list is the screen");
    };
    assert_eq!(page, 0, "the one-network list was drawn on its first page");
}

#[test]
fn a_new_setup_opens_on_the_first_page_without_the_last_setups_networks() {
    let names = ["A", "B", "C", "D", "E", "F"];
    let entries: Vec<_> = (0..).zip(names).map(|(id, ssid)| entry(id, ssid)).collect();
    let mut overlay = list_showing(&entries);
    let next = list_target(&mut overlay, &ui::ListKey::Arrow(ui::Arrow::Next));
    let _ = tap(&mut overlay, next);

    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);

    let DeviceInfoView::ChooseWifi { networks, page, .. } = overlay.view() else {
        panic!("BUG: a reconfiguring Wi-Fi-only board shows the list");
    };
    assert_eq!(
        (page, networks.is_empty()),
        (0, true),
        "the list waits for the new setup's own scan"
    );
}

#[test]
fn a_tap_on_refresh_asks_for_a_scan() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let refresh = list_target(&mut overlay, &ui::ListKey::Refresh);
    let _ = tap(&mut overlay, refresh);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan]
    );
}

/// Whether the list screen shows its Refresh turning.
fn shows_refreshing(overlay: &DeviceInfoOverlay) -> bool {
    matches!(
        overlay.view(),
        DeviceInfoView::ChooseWifi {
            refreshing: true,
            ..
        }
    )
}

fn tap_refresh(overlay: &mut DeviceInfoOverlay) {
    let refresh = list_target(overlay, &ui::ListKey::Refresh);
    let _ = tap(overlay, refresh);
}

#[test]
fn a_tap_on_refresh_turns_it_until_a_scan_is_in() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    tap_refresh(&mut overlay);
    let tapped = shows_refreshing(&overlay);
    overlay.on_wifi_network(&entry(1, "HomeNet"));
    overlay.on_wifi_scan_done();
    assert_eq!((tapped, shows_refreshing(&overlay)), (true, false));
}

#[test]
fn a_failed_scan_keeps_the_list() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let before = shown_list(&overlay).map(|(networks, _)| networks);
    overlay.on_wifi_scan_failed();
    assert_eq!(shown_list(&overlay).map(|(networks, _)| networks), before);
}

#[test]
fn a_failed_scan_stops_refresh_turning() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    tap_refresh(&mut overlay);
    let tapped = shows_refreshing(&overlay);
    overlay.on_wifi_scan_failed();
    assert_eq!((tapped, shows_refreshing(&overlay)), (true, false));
}

#[test]
fn a_tap_on_a_turning_refresh_asks_for_no_second_scan() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    tap_refresh(&mut overlay);
    let _ = overlay.drain_wifi_setup_requests();
    tap_refresh(&mut overlay);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [],
        "each scan takes the setup AP off the air"
    );
}

#[test]
fn a_refresh_whose_answer_is_lost_stops_turning_after_its_bound() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    tap_refresh(&mut overlay);
    let asked = t0() + Duration::from_secs(1);
    overlay.tick(asked);
    overlay.tick(asked + Duration::from_secs(29));
    let waiting = shows_refreshing(&overlay);
    let gave_up = overlay.tick(asked + Duration::from_secs(30));
    assert_eq!(
        (waiting, shows_refreshing(&overlay), gave_up.wants_render),
        (true, false, true)
    );
}

#[test]
fn a_refresh_while_the_lists_own_scan_is_out_waits_for_that_one() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    overlay.tick(t0() + Duration::from_secs(10));
    let _ = overlay.drain_wifi_setup_requests();
    tap_refresh(&mut overlay);
    let asked = overlay.drain_wifi_setup_requests();
    let tapped = shows_refreshing(&overlay);
    overlay.on_wifi_scan_done();
    assert_eq!(
        (asked, tapped, shows_refreshing(&overlay)),
        (vec![], true, false),
        "each scan takes the setup AP off the air"
    );
}

#[test]
fn the_list_scans_again_ten_seconds_after_a_refresh() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    tap_refresh(&mut overlay);
    overlay.tick(t0() + Duration::from_secs(8));
    overlay.on_wifi_scan_done();
    let _ = overlay.drain_wifi_setup_requests();
    overlay.tick(t0() + Duration::from_secs(10));
    let at_the_old_time = overlay.drain_wifi_setup_requests();
    overlay.tick(t0() + Duration::from_secs(18));
    assert_eq!(
        (at_the_old_time, overlay.drain_wifi_setup_requests()),
        (vec![], vec![WifiSetupRequest::Scan])
    );
}

#[test]
fn a_lost_answer_to_the_lists_own_scan_holds_it_back_only_until_its_bound() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let asked = t0() + Duration::from_secs(10);
    overlay.tick(asked);
    let _ = overlay.drain_wifi_setup_requests();
    overlay.tick(asked + Duration::from_secs(20));
    let waiting = overlay.drain_wifi_setup_requests();
    overlay.tick(asked + Duration::from_secs(30));
    assert_eq!(
        (waiting, overlay.drain_wifi_setup_requests()),
        (vec![], vec![WifiSetupRequest::Scan])
    );
}

#[test]
fn leaving_the_list_ends_its_refresh() {
    let mut overlay = list_showing(&[open(1, "CafeGuest")]);
    tap_refresh(&mut overlay);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "CafeGuest");
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    assert!(!overlay.wifi.refreshing());
}

/// The way the list screen shows, when it is the screen.
fn shown_way(overlay: &DeviceInfoOverlay) -> Option<SetupMode> {
    match shown_list(overlay)?.1 {
        SetupWays::DeviceOnly => None,
        SetupWays::Both { shown, .. } => Some(shown),
    }
}

/// `overlay` switched to `mode` by a tap on its segment.
fn switch_to(overlay: &mut DeviceInfoOverlay, mode: SetupMode) {
    let segment = list_target(overlay, &ui::ListKey::Mode(mode));
    assert_eq!(
        tap(overlay, segment).next,
        NextFrame::Rebuild,
        "the other way is drawn on the next frame"
    );
}

#[test]
fn a_setup_without_its_ap_offers_no_other_way() {
    let mut overlay = wifi_only_board();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    let (_, ways) = shown_list(&overlay).expect("BUG: the list is the screen");
    assert_eq!(ways, SetupWays::DeviceOnly);
}

#[test]
fn a_tap_on_the_other_way_switches_to_it_and_back() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    switch_to(&mut overlay, SetupMode::Browser);
    assert_eq!(shown_way(&overlay), Some(SetupMode::Browser));
    switch_to(&mut overlay, SetupMode::OnDevice);
    assert_eq!(shown_way(&overlay), Some(SetupMode::OnDevice));
}

#[test]
fn the_browser_way_stops_the_list_scanning_and_the_way_back_scans_once() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    switch_to(&mut overlay, SetupMode::Browser);
    let away = overlay.tick(t0() + Duration::from_secs(10));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [],
        "a scan would take the AP the browser's way relies on off the air"
    );
    assert_eq!(away.next_wake, None, "nothing to wake for");

    switch_to(&mut overlay, SetupMode::OnDevice);
    overlay.tick(t0() + Duration::from_secs(11));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan]
    );
}

#[test]
fn a_joined_client_stops_the_list_scanning() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    overlay.on_wifi_setup_client(true);
    overlay.tick(t0() + Duration::from_secs(10));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [],
        "a scan would drop the client off the AP"
    );
}

#[test]
fn a_client_joining_leaves_the_browsers_way_shown() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    switch_to(&mut overlay, SetupMode::Browser);
    overlay.on_wifi_setup_client(true);
    assert_eq!(shown_way(&overlay), Some(SetupMode::Browser));
}

#[test]
fn the_list_scans_again_once_the_client_leaves() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    overlay.on_wifi_setup_client(true);
    overlay.tick(t0() + Duration::from_secs(10));
    overlay.on_wifi_setup_client(false);
    overlay.tick(t0() + Duration::from_secs(11));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan],
        "the list stopped only for the client's sake"
    );
}

#[test]
fn a_failed_join_returns_to_the_way_it_left() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    switch_to(&mut overlay, SetupMode::Browser);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");
    overlay.on_access_point(Some(&setup_ap()));
    assert_eq!(shown_way(&overlay), Some(SetupMode::Browser));
}

#[test]
fn a_new_setup_opens_on_the_device_way_again() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    switch_to(&mut overlay, SetupMode::Browser);
    overlay.on_device_state(DeviceState::Operational, false);
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    assert_eq!(shown_way(&overlay), Some(SetupMode::OnDevice));
}

#[test]
fn a_finger_landing_on_the_list_asks_for_the_frame_that_shows_it_held() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let (x, y) = list_target(&mut overlay, &ui::ListKey::network(&entry(1, "HomeNet")));
    overlay.dirty = false;
    overlay.on_touch(TouchEvent::Down { id: 0, x, y });
    assert!(overlay.dirty);
    assert_eq!(
        overlay
            .render(
                &mut recorder_for(PANEL),
                PANEL,
                &english(),
                FrameKind::Fresh
            )
            .next,
        NextFrame::Rebuild,
        "the press shows on the frame after the one that saw it"
    );
}
