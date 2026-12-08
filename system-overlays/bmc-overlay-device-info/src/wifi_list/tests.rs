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

use std::num::NonZeroUsize;

use bmc_system_overlay::{WifiNetworkId, WifiScanEntry};

use super::WifiList;

const FOUR: NonZeroUsize = NonZeroUsize::new(4).expect("BUG: four is not zero");

fn network(id: u32, ssid: &str, signal_dbm: i32, secured: bool) -> WifiScanEntry {
    WifiScanEntry {
        id: WifiNetworkId::new(id),
        ssid: ssid.to_owned(),
        signal_dbm,
        secured,
    }
}

/// `count` secured networks, `Net 0` the strongest.
fn networks(count: u32) -> impl Iterator<Item = WifiScanEntry> {
    (0..count).map(|i| {
        let dbm = -40 - i32::try_from(i).expect("BUG: a test list is short");
        network(i, &format!("Net {i}"), dbm, true)
    })
}

fn names(list: &WifiList) -> Vec<&str> {
    list.page(0, NonZeroUsize::MAX)
        .networks
        .iter()
        .map(|n| n.ssid.as_str())
        .collect()
}

#[test]
fn a_name_seen_twice_is_listed_once_as_its_strongest_entry() {
    let list = WifiList::new(
        [
            network(1, "Home", -80, true),
            network(2, "Home", -50, true),
            network(3, "Home", -70, true),
        ],
        None,
    );
    assert_eq!(list, WifiList(vec![network(2, "Home", -50, true)]));
}

#[test]
fn a_louder_open_network_does_not_hide_a_secured_one_of_its_name() {
    let list = WifiList::new(
        [
            network(1, "Home", -70, true),
            network(2, "Home", -40, false),
            network(3, "Home", -60, false),
        ],
        None,
    );
    assert_eq!(
        list,
        WifiList(vec![
            network(2, "Home", -40, false),
            network(1, "Home", -70, true),
        ])
    );
}

#[test]
fn twins_of_equal_signal_list_the_secured_one_first() {
    let list = WifiList::new(
        [
            network(1, "Home", -50, false),
            network(2, "Home", -50, true),
        ],
        None,
    );
    assert_eq!(
        list,
        WifiList(vec![
            network(2, "Home", -50, true),
            network(1, "Home", -50, false),
        ])
    );
}

#[test]
fn the_setup_network_is_not_offered() {
    let list = WifiList::new(
        [
            network(1, "Deck AP", -30, false),
            network(2, "Home", -60, true),
        ],
        Some("Deck AP"),
    );
    assert_eq!(names(&list), ["Home"]);
}

#[test]
fn stronger_networks_come_first_and_equal_ones_by_name() {
    let list = WifiList::new(
        [
            network(1, "Weak", -85, true),
            network(2, "Beta", -60, true),
            network(3, "Strong", -40, true),
            network(4, "Alpha", -60, true),
        ],
        None,
    );
    assert_eq!(names(&list), ["Strong", "Alpha", "Beta", "Weak"]);
}

#[test]
fn the_last_page_holds_what_is_left() {
    let list = WifiList::new(networks(9), None);
    let last = list.page(2, FOUR);
    assert_eq!((last.index, last.count), (2, 3));
    assert_eq!(last.networks.len(), 1, "9 networks, 4 per page");
    assert_eq!((last.previous(), last.next()), (Some(1), None));
}

#[test]
fn a_page_past_the_end_shows_the_last_one_and_turns_back_from_it() {
    let list = WifiList::new(networks(5), None);
    let page = list.page(7, FOUR);
    assert_eq!(page.index, 1);
    assert_eq!(page.networks[0].ssid, "Net 4");
    assert_eq!(
        page.previous(),
        Some(0),
        "back from the page shown, not the one asked for"
    );
}

#[test]
fn an_empty_list_is_one_empty_page() {
    let empty = WifiList::default();
    let page = empty.page(3, FOUR);
    assert_eq!((page.index, page.count), (0, 1));
    assert!(page.networks.is_empty());
    assert_eq!((page.previous(), page.next()), (None, None));
}

#[test]
fn the_first_page_turns_only_forward() {
    let list = WifiList::new(networks(9), None);
    let first = list.page(0, FOUR);
    assert_eq!((first.previous(), first.next()), (None, Some(1)));
}
