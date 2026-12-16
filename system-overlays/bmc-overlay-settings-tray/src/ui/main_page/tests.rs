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

use bmc_forge_ui::{Theme, Toggle};
use bmc_render::ui::Node;

use super::{
    ALARMS_KEY, AlarmsTile, CONTINUE_SETUP_KEY, MainIcons, MainPage, NightTile, QR_SIZE,
    VOLUME_SLIDER_KEY,
};
use crate::ui::settings::Connection;
use crate::ui::test_support::{answers, children, english, shows, texts};
use crate::ui::{BRIGHTNESS_SLIDER_KEY, CLOSE_KEY, NIGHT_MODE_KEY};

fn night(state: Toggle, pending: bool) -> NightTile<'static> {
    NightTile {
        state,
        pending,
        next_switch: Some("06:30"),
    }
}

fn page(edit: impl FnOnce(&mut MainPage<'_>)) -> Node {
    let intl = english();
    let theme = Theme::default();
    let mut page = MainPage {
        intl: &intl,
        theme: &theme,
        width: 1_280.0,
        height: 480.0,
        icons: MainIcons::default(),
        volume: Some(40),
        brightness: Some(70),
        dragging: None,
        night: Some(night(Toggle::On, false)),
        alarms: Some(AlarmsTile {
            detail: Some("Next: Tue, 07:00"),
        }),
        connection: Connection::Wifi(Some("Home")),
        ip: Some("192.168.1.42"),
        hostname: Some("braiins-deck"),
        press: None,
    };
    edit(&mut page);
    page.view()
}

#[test]
fn every_control_answers_a_touch() {
    let tree = page(|_| {});
    for key in [
        VOLUME_SLIDER_KEY,
        BRIGHTNESS_SLIDER_KEY,
        NIGHT_MODE_KEY,
        ALARMS_KEY,
        crate::ui::settings::OPEN_KEY,
        CLOSE_KEY,
    ] {
        assert!(answers(&tree, key), "{key} missing");
    }
}

#[test]
fn restart_and_reconfigure_live_in_settings_not_here() {
    let tree = page(|_| {});
    for key in [crate::ui::RESTART_KEY, crate::ui::WIFI_RECONFIG_KEY] {
        assert!(!answers(&tree, key), "{key} on the main page");
    }
}

#[test]
fn a_deck_without_sound_draws_no_volume_slider() {
    let tree = page(|page| page.volume = None);
    assert!(!answers(&tree, VOLUME_SLIDER_KEY));
}

#[test]
fn a_compositor_without_alarms_draws_no_alarms_tile() {
    let tree = page(|page| page.alarms = None);
    assert!(!answers(&tree, ALARMS_KEY));
}

#[test]
fn night_mode_on_says_when_it_turns_off() {
    let tree = page(|_| {});
    assert!(
        texts(&tree)
            .iter()
            .any(|text| text.starts_with("On") && text.contains("off at 06:30"))
    );
}

#[test]
fn a_slow_night_request_says_it_is_turning_and_drops_the_schedule() {
    let tree = page(|page| page.night = Some(night(Toggle::Off, true)));
    assert!(
        texts(&tree)
            .iter()
            .any(|text| text.contains("Turning off…"))
    );
    assert!(!texts(&tree).iter().any(|text| text.contains("06:30")));
}

#[test]
fn the_addresses_show_beside_the_qr() {
    let tree = page(|_| {});
    for text in ["192.168.1.42", "braiins-deck", "Home"] {
        assert!(shows(&tree, text), "{text} missing from {:?}", texts(&tree));
    }
}

/// Every canvas the QR card's size, at any depth.
fn qr_cards(node: &Node) -> usize {
    let own = matches!(
        node,
        Node::Canvas { props, .. }
            if (props.width - QR_SIZE).abs() < 0.5 && (props.height - QR_SIZE).abs() < 0.5
    );
    usize::from(own)
        + children(node)
            .into_iter()
            .flatten()
            .map(qr_cards)
            .sum::<usize>()
}

#[test]
fn without_an_address_the_qr_keeps_its_place() {
    let offline = page(|page| page.ip = None);
    assert_eq!(qr_cards(&offline), 1, "the addresses would move up");
}

#[test]
fn setup_mode_offers_the_way_back_to_the_setup_screen() {
    let tree = page(|page| page.connection = Connection::Setup("Braiins-Deck-Setup-A1B2C3"));
    assert!(answers(&tree, CONTINUE_SETUP_KEY));
}

#[test]
fn setup_mode_leaves_the_setup_steps_to_the_setup_screen() {
    let tree = page(|page| page.connection = Connection::Setup("Braiins-Deck-Setup-A1B2C3"));
    for text in ["Braiins-Deck-Setup-A1B2C3", "192.168.1.42", "braiins-deck"] {
        assert!(!shows(&tree, text), "{text} on the main page in setup mode");
    }
}

#[test]
fn outside_setup_there_is_no_setup_to_continue() {
    assert!(!answers(&page(|_| {}), CONTINUE_SETUP_KEY));
}
