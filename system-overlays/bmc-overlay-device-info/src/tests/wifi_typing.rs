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

//! Typing a password over the list, and a network typed in by hand.

use super::*;

/// The keyboard's Cancel, whose touch key it keeps to itself.
pub(super) const KEYBOARD_CANCEL: &str = "kb::cancel";

/// Where the last render laid out the keyboard's `key`.
fn keyboard_key(overlay: &DeviceInfoOverlay, key: &str) -> (f64, f64) {
    let rect = overlay
        .render_state
        .element_bounds(key)
        .unwrap_or_else(|| panic!("{key} is not on the keyboard"));
    let (x, y) = rect.centre();
    (f64::from(x), f64::from(y))
}

fn letter_key(code: bmc_render_keyboard::KeyCode) -> String {
    bmc_render_keyboard::letters_touch_key(&bmc_render_keyboard::layout::QWERTY_US, |key| {
        key == code
    })
    .unwrap_or_else(|| panic!("{code:?} is on the letters layer"))
}

/// A list showing HomeNet, secured, with its password keyboard open.
pub(super) fn typing_for_home_net() -> DeviceInfoOverlay {
    typing_for_home_net_on(PANEL)
}

fn typing_for_home_net_on(panel: OverlayViewport) -> DeviceInfoOverlay {
    let mut overlay = list_showing(&[entry(1, "HomeNet"), open(2, "Cafe Guest")]);
    let home = list_target_on(
        &mut overlay,
        panel,
        &ui::ListKey::network(&entry(1, "HomeNet")),
    );
    let _ = tap_on(&mut overlay, panel, home);
    let _ = overlay.render(
        &mut recorder_for(panel),
        panel,
        &english(),
        FrameKind::Fresh,
    );
    overlay
}

#[test]
fn a_tap_on_a_secured_network_opens_its_password_keyboard_over_the_list() {
    let mut overlay = typing_for_home_net();
    assert!(overlay.covers_scene(), "the keyboard takes the screen");
    let _ = keyboard_key(&overlay, KEYBOARD_CANCEL);
    assert_eq!(
        overlay.animation_frame_delay_ms(),
        KEYBOARD_FRAME_DELAY_MS,
        "the keyboard follows a finger at the panel's rate"
    );
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [],
        "nothing joins before Connect"
    );
}

#[test]
fn an_idle_keyboard_asks_for_its_next_frame_by_the_cursors_blink() {
    let mut overlay = typing_for_home_net();
    let outcome = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::AnimationOnly,
    );
    assert!(
        matches!(outcome.host_frame_delay_ms, Some(1..=600)),
        "with no frame due by its 600 ms blink the cursor would freeze, got {:?}",
        outcome.host_frame_delay_ms
    );
}

#[test]
fn connect_on_an_empty_password_keeps_the_keyboard_and_joins_nothing() {
    use bmc_render_keyboard::KeyCode;
    let mut overlay = typing_for_home_net();
    let connect = keyboard_key(&overlay, &letter_key(KeyCode::Enter));
    let _ = tap(&mut overlay, connect);
    assert_eq!(overlay.drain_wifi_setup_requests(), []);
    assert!(
        overlay.covers_scene(),
        "the keyboard waits for the password"
    );
}

#[test]
fn typing_a_password_and_connecting_asks_to_join_with_it() {
    use bmc_render_keyboard::KeyCode;
    let mut overlay = typing_for_home_net();
    for letter in ['p', 'w'] {
        let key = keyboard_key(&overlay, &letter_key(KeyCode::Char(letter)));
        let _ = tap(&mut overlay, key);
    }
    let connect = keyboard_key(&overlay, &letter_key(KeyCode::Enter));
    let _ = tap(&mut overlay, connect);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Connect {
            ticket: WifiJoinTicket(0),
            id: bmc_system_overlay::WifiNetworkId::new(1),
            password: Some("pw".to_owned()),
        }]
    );
    assert!(!overlay.covers_scene(), "Connect closes the keyboard");
}

#[test]
fn a_bmm101_types_a_password_on_the_phone_pad() {
    use bmc_render_keyboard::{KeyCode, multi_tap_touch_key};
    let phone_key = |code| {
        multi_tap_touch_key(|key| key == code)
            .unwrap_or_else(|| panic!("{code:?} is on the phone pad"))
    };
    let mut overlay = typing_for_home_net_on(BMM101_PANEL);
    let two = keyboard_key(
        &overlay,
        &phone_key(KeyCode::MultiTap(
            bmc_render_keyboard::layout::PhoneDigit::Two,
        )),
    );
    for _ in 0..2 {
        let _ = tap_on(&mut overlay, BMM101_PANEL, two);
    }
    let connect = keyboard_key(&overlay, &phone_key(KeyCode::Enter));
    let _ = tap_on(&mut overlay, BMM101_PANEL, connect);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Connect {
            ticket: WifiJoinTicket(0),
            id: bmc_system_overlay::WifiNetworkId::new(1),
            password: Some("b".to_owned()),
        }],
        "two presses of 2 turn its letter to b, and Connect types it for good"
    );
}

#[test]
fn cancel_returns_to_the_list_on_the_page_it_left() {
    let networks: Vec<_> = (1..=10).map(|i| entry(i, &format!("Net {i}"))).collect();
    let mut overlay = list_showing(&networks);
    let next = list_target(&mut overlay, &ui::ListKey::Arrow(ui::Arrow::Next));
    let _ = tap_drawing_the_press(&mut overlay, next);
    let DeviceInfoView::ChooseWifi { page, .. } = overlay.view() else {
        panic!("BUG: the list is the screen");
    };
    assert_eq!(page, 1, "the arrow turned the page");
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    let on_page = networks
        .iter()
        .map(ui::ListKey::network)
        .find(|row| overlay.render_state.element_bounds(&row.key()).is_some())
        .expect("BUG: the second page shows a network");
    let row = list_target(&mut overlay, &on_page);
    let _ = tap(&mut overlay, row);
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );

    let cancel = keyboard_key(&overlay, KEYBOARD_CANCEL);
    let _ = tap(&mut overlay, cancel);
    assert!(!overlay.covers_scene(), "Cancel closes the keyboard");
    assert_eq!(overlay.drain_wifi_setup_requests(), []);
    let DeviceInfoView::ChooseWifi { page, .. } = overlay.view() else {
        panic!("BUG: the list is the screen again");
    };
    assert_eq!(page, 1);
}

#[test]
fn the_list_waits_out_the_keyboard_and_scans_once_it_is_back() {
    let mut overlay = typing_for_home_net();
    overlay.tick(t0() + Duration::from_secs(20));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [],
        "no scans under the keyboard"
    );
    let cancel = keyboard_key(&overlay, KEYBOARD_CANCEL);
    assert_eq!(
        tap(&mut overlay, cancel).next,
        NextFrame::Rebuild,
        "the closing frame wakes the tick that scans"
    );
    overlay.tick(t0() + Duration::from_secs(21));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan]
    );
}

/// Where a fresh render lays out the form's
/// or the picker's `target`, if it draws it live.
fn manual_target(overlay: &mut DeviceInfoOverlay, target: ui::ManualKey) -> Option<(f64, f64)> {
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    let (x, y) = overlay.render_state.element_bounds(&target.key())?.centre();
    Some((f64::from(x), f64::from(y)))
}

fn tap_manual(overlay: &mut DeviceInfoOverlay, target: ui::ManualKey) {
    let at = manual_target(overlay, target)
        .unwrap_or_else(|| panic!("{target:?} is not live on screen"));
    let _ = tap_drawing_the_press(overlay, at);
}

/// Type `text` on the open keyboard and confirm it.
fn type_and_confirm(overlay: &mut DeviceInfoOverlay, text: &str) {
    use bmc_render_keyboard::KeyCode;
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    for letter in text.chars() {
        let key = keyboard_key(overlay, &letter_key(KeyCode::Char(letter)));
        let _ = tap(overlay, key);
    }
    let confirm = keyboard_key(overlay, &letter_key(KeyCode::Enter));
    let _ = tap(overlay, confirm);
}

fn shown_form(overlay: &DeviceInfoOverlay) -> ManualWifi {
    let DeviceInfoView::ManualWifi(form) = overlay.view() else {
        panic!("BUG: the form is the screen");
    };
    form
}

/// The list with "Other…" tapped and `name` typed into its form.
fn form_named(name: &str) -> DeviceInfoOverlay {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let other = list_target(&mut overlay, &ui::ListKey::OtherNetwork);
    let _ = tap_drawing_the_press(&mut overlay, other);
    tap_manual(&mut overlay, ui::ManualKey::Name);
    type_and_confirm(&mut overlay, name);
    overlay
}

#[test]
fn other_opens_a_blank_form_that_joins_nothing_by_itself() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let other = list_target(&mut overlay, &ui::ListKey::OtherNetwork);
    let _ = tap_drawing_the_press(&mut overlay, other);
    assert_eq!(shown_form(&overlay), ManualWifi::blank());
    assert_eq!(
        manual_target(&mut overlay, ui::ManualKey::Connect),
        None,
        "Connect waits for a name and a password"
    );
    assert_eq!(overlay.drain_wifi_setup_requests(), []);
}

#[test]
fn a_typed_network_joins_by_its_name_and_password() {
    let mut overlay = form_named("hid");
    assert_eq!(
        manual_target(&mut overlay, ui::ManualKey::Connect),
        None,
        "a secured network waits for its password"
    );
    tap_manual(&mut overlay, ui::ManualKey::Password);
    type_and_confirm(&mut overlay, "pw");
    tap_manual(&mut overlay, ui::ManualKey::Connect);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::ConnectHidden {
            ticket: WifiJoinTicket(0),
            ssid: "hid".to_owned(),
            security: WifiSecurity::Wpa2,
            password: Some("pw".to_owned()),
        }]
    );
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting {
            link: Link::Wifi {
                ssid: Some("hid".to_owned())
            }
        },
        "under way at once, as a join from the list"
    );
}

#[test]
fn an_open_network_drops_the_password_row_and_joins_without_one() {
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::Password);
    type_and_confirm(&mut overlay, "pw");
    tap_manual(&mut overlay, ui::ManualKey::Security);
    tap_manual(&mut overlay, ui::ManualKey::Pick(WifiSecurity::None));
    assert_eq!(
        manual_target(&mut overlay, ui::ManualKey::Password),
        None,
        "an open network has no password to type"
    );
    tap_manual(&mut overlay, ui::ManualKey::Connect);
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::ConnectHidden {
            ticket: WifiJoinTicket(0),
            ssid: "hid".to_owned(),
            security: WifiSecurity::None,
            password: None,
        }]
    );
}

#[test]
fn back_from_the_picker_keeps_the_security() {
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::Security);
    tap_manual(&mut overlay, ui::ManualKey::KeepSecurity);
    let form = shown_form(&overlay);
    assert_eq!(
        (form.screen, form.security),
        (ManualScreen::Form, WifiSecurity::Wpa2)
    );
}

#[test]
fn the_list_does_not_scan_under_the_form() {
    let mut overlay = list_showing(&[entry(1, "HomeNet")]);
    let other = list_target(&mut overlay, &ui::ListKey::OtherNetwork);
    let _ = tap_drawing_the_press(&mut overlay, other);
    overlay.tick(t0() + Duration::from_secs(20));
    assert_eq!(overlay.drain_wifi_setup_requests(), []);
    tap_manual(&mut overlay, ui::ManualKey::ToNetworks);
    overlay.tick(t0() + Duration::from_secs(21));
    assert_eq!(
        overlay.drain_wifi_setup_requests(),
        [WifiSetupRequest::Scan],
        "back on the list, it scans at once"
    );
}

#[test]
fn networks_drops_the_form_for_the_list() {
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::ToNetworks);
    assert!(matches!(overlay.view(), DeviceInfoView::ChooseWifi { .. }));
    assert_eq!(overlay.drain_wifi_setup_requests(), []);
}

#[test]
fn other_reopens_the_form_left_by_networks_with_all_but_the_password() {
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::Password);
    type_and_confirm(&mut overlay, "pw");
    tap_manual(&mut overlay, ui::ManualKey::ToNetworks);
    let other = list_target(&mut overlay, &ui::ListKey::OtherNetwork);
    let _ = tap_drawing_the_press(&mut overlay, other);
    assert_eq!(
        shown_form(&overlay),
        ManualWifi {
            ssid: "hid".to_owned(),
            ..ManualWifi::blank()
        }
    );
}

#[test]
fn the_name_keyboard_opens_on_the_name_already_typed() {
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::Name);
    type_and_confirm(&mut overlay, "e");
    assert_eq!(
        shown_form(&overlay).ssid,
        "hide",
        "the letter typed goes on after the name, not in place of it"
    );
}

#[test]
fn the_keyboards_back_returns_to_the_form_unchanged() {
    use bmc_render_keyboard::KeyCode;
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::Name);
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    let letter = keyboard_key(&overlay, &letter_key(KeyCode::Char('x')));
    let _ = tap(&mut overlay, letter);
    let back = keyboard_key(&overlay, KEYBOARD_CANCEL);
    let _ = tap(&mut overlay, back);
    assert_eq!(shown_form(&overlay).ssid, "hid");
}

#[test]
fn a_failed_join_from_the_form_reopens_it_with_all_but_the_password() {
    let mut overlay = form_named("hid");
    tap_manual(&mut overlay, ui::ManualKey::Password);
    type_and_confirm(&mut overlay, "pw");
    tap_manual(&mut overlay, ui::ManualKey::Connect);
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");
    assert!(shown_failure(&overlay).is_some(), "the list shows why");
    let close = list_target(&mut overlay, &ui::ListKey::DismissFailure);
    let _ = tap_drawing_the_press(&mut overlay, close);
    let other = list_target(&mut overlay, &ui::ListKey::OtherNetwork);
    let _ = tap_drawing_the_press(&mut overlay, other);
    assert_eq!(
        shown_form(&overlay),
        ManualWifi {
            ssid: "hid".to_owned(),
            ..ManualWifi::blank()
        }
    );
}
