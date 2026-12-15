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

use bmc_forge_ui::Theme;
use bmc_forge_ui::motion::HoldSample;
use bmc_forge_ui::toggle_tile::TileFeedback;
use bmc_render::ui::{Draw, Node, SvgId, interaction_keys};

use super::alarms::{AlarmData, AlarmListView};
use super::system::{RestartHint, SystemView};
use super::{Category, Connection, ForgeIcons, NetworkPage, ReconfigureHint, SettingsScreen};
use crate::ui::test_support::{children, english, shows, texts};

fn network() -> NetworkPage<'static> {
    NetworkPage {
        connection: Connection::Wifi(Some("Home")),
        ip: Some("192.168.1.42"),
        hostname: Some("braiins-deck"),
        hint: ReconfigureHint::Rest,
        feedback: TileFeedback::default(),
    }
}

fn screen(category: Category, alarms: bool, network: NetworkPage<'_>) -> Node {
    let intl = english();
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category,
        categories: Category::offered(alarms),
        icons: ForgeIcons::default(),
        press: None,
        network,
        system_version: Some("26.12.0"),
        product_name: Some("Braiins Deck"),
        alarms: &AlarmData::default(),
        alarm_list: &AlarmListView::default(),
        editor: None,
        system: &SystemView::default(),
    }
    .view()
}

fn draws(node: &Node) -> Vec<Draw> {
    if let Node::Canvas { draws, .. } = node {
        return draws.clone();
    }
    children(node)
        .into_iter()
        .flatten()
        .flat_map(draws)
        .collect()
}

fn arcs(node: &Node) -> usize {
    draws(node)
        .iter()
        .filter(|draw| matches!(draw, Draw::Arc { .. }))
        .count()
}

#[test]
fn the_column_offers_alarms_only_where_the_compositor_lists_them() {
    let with = interaction_keys(&screen(Category::Network, true, network()));
    let without = interaction_keys(&screen(Category::Network, false, network()));
    assert!(with.iter().any(|key| key == Category::Alarms.key()));
    assert!(!without.iter().any(|key| key == Category::Alarms.key()));
    for keys in [with, without] {
        for category in [Category::Network, Category::System] {
            assert!(keys.iter().any(|key| key == category.key()), "{keys:?}");
        }
    }
}

#[test]
fn settings_opens_on_the_columns_top_category() {
    for alarms in [true, false] {
        assert_eq!(
            Some(&Category::first(alarms)),
            Category::offered(alarms).first(),
            "alarms: {alarms}"
        );
    }
}

#[test]
fn the_page_is_titled_after_its_category() {
    let tree = screen(Category::System, true, network());
    let titles = texts(&tree);
    assert_eq!(
        titles.iter().filter(|text| *text == "System").count(),
        2,
        "the column's entry and the page's title: {titles:?}"
    );
}

#[test]
fn the_network_page_names_the_network_and_the_addresses() {
    let tree = screen(Category::Network, true, network());
    for text in ["Home", "192.168.1.42", "braiins-deck"] {
        assert!(shows(&tree, text), "{text} missing from {:?}", texts(&tree));
    }
}

#[test]
fn the_cable_names_itself_in_place_of_a_network() {
    let tree = screen(
        Category::Network,
        true,
        NetworkPage {
            connection: Connection::Cable,
            ..network()
        },
    );
    assert!(shows(&tree, "Ethernet"));
}

#[test]
fn no_network_reads_not_configured() {
    let tree = screen(
        Category::Network,
        true,
        NetworkPage {
            connection: Connection::Wifi(None),
            ..network()
        },
    );
    assert!(shows(&tree, "Not configured"));
}

#[test]
fn a_hold_counts_down_under_its_ring() {
    let holding = screen(
        Category::Network,
        true,
        NetworkPage {
            hint: ReconfigureHint::Holding { seconds_left: 3 },
            feedback: TileFeedback {
                hold: Some(HoldSample { ring: Some(0.4) }),
                ..TileFeedback::default()
            },
            ..network()
        },
    );
    assert!(shows(&holding, "Setup starts in 3 s · release to cancel"));
    assert_eq!(arcs(&holding), 1);
}

#[test]
fn a_resting_row_draws_no_ring() {
    let tree = screen(Category::Network, true, network());
    assert!(shows(&tree, "Hold 5 s to choose another network"));
    assert_eq!(arcs(&tree), 0);
}

#[test]
fn a_deck_that_cannot_start_setup_says_so_and_takes_no_ring() {
    let tree = screen(
        Category::Network,
        true,
        NetworkPage {
            hint: ReconfigureHint::Unavailable,
            feedback: TileFeedback {
                hold: Some(HoldSample { ring: Some(0.4) }),
                ..TileFeedback::default()
            },
            ..network()
        },
    );
    assert!(shows(&tree, "Not available on this Deck"));
    assert_eq!(arcs(&tree), 0);
}

#[test]
fn the_system_entry_sums_up_the_version() {
    let tree = screen(Category::Network, true, network());
    assert!(shows(&tree, "Version 26.12.0"));
}

fn system_page(system: &SystemView) -> Node {
    let intl = english();
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category: Category::System,
        categories: Category::offered(true),
        icons: ForgeIcons::default(),
        press: None,
        network: network(),
        system_version: Some("26.12.0"),
        product_name: Some("Braiins Deck"),
        alarms: &AlarmData::default(),
        alarm_list: &AlarmListView::default(),
        editor: None,
        system,
    }
    .view()
}

fn restart(hint: RestartHint) -> SystemView {
    SystemView {
        hint,
        ..SystemView::default()
    }
}

#[test]
fn the_system_page_names_the_deck_and_its_version() {
    let tree = system_page(&SystemView::default());
    for text in ["Braiins Deck", "System version 26.12.0"] {
        assert!(shows(&tree, text), "{text} missing from {:?}", texts(&tree));
    }
}

#[test]
fn a_resting_restart_row_says_how_long_to_hold_and_draws_no_ring() {
    let tree = system_page(&SystemView::default());
    assert!(shows(&tree, "Hold 5 s to restart the Deck"));
    assert_eq!(arcs(&tree), 0);
}

#[test]
fn a_restart_hold_counts_down_under_its_ring() {
    let tree = system_page(&SystemView {
        feedback: TileFeedback {
            hold: Some(HoldSample { ring: Some(0.4) }),
            ..TileFeedback::default()
        },
        ..restart(RestartHint::Holding { seconds_left: 3 })
    });
    assert!(shows(&tree, "Restarting in 3 s · release to cancel"));
    assert_eq!(arcs(&tree), 1);
}

#[test]
fn a_completed_hold_says_the_deck_is_restarting() {
    let tree = system_page(&restart(RestartHint::Restarting));
    assert!(shows(&tree, "Restarting…"));
}

#[test]
fn a_declined_restart_gives_bmcs_reason() {
    let tree = system_page(&SystemView {
        declined_reason: Some("An upgrade is in progress".to_owned()),
        ..restart(RestartHint::Declined)
    });
    assert!(shows(&tree, "Can't restart now: An upgrade is in progress"));
}

#[test]
fn a_failed_restart_asks_to_try_again() {
    let tree = system_page(&restart(RestartHint::Failed));
    assert!(shows(&tree, "Couldn't restart. Try again."));
}

#[test]
fn a_compositor_that_cannot_restart_says_so_and_takes_no_ring() {
    let tree = system_page(&SystemView {
        feedback: TileFeedback {
            hold: Some(HoldSample { ring: Some(0.4) }),
            ..TileFeedback::default()
        },
        ..restart(RestartHint::Unavailable)
    });
    assert!(shows(&tree, "Not available on this Deck"));
    assert_eq!(arcs(&tree), 0);
}

#[test]
fn a_cable_takes_the_cable_icon_and_a_network_the_wifi_one() {
    let id = |raw| SvgId::from_wire(raw).expect("BUG: test SvgId must be non-zero");
    let icons = ForgeIcons {
        ethernet: Some(id(1)),
        wifi: Some(id(2)),
        ..ForgeIcons::default()
    };
    assert_eq!(
        [
            Connection::Cable.icon(&icons),
            Connection::Wifi(Some("Home")).icon(&icons),
            Connection::Setup("Braiins-Deck-Setup").icon(&icons),
        ],
        [Some(id(1)), Some(id(2)), Some(id(2))]
    );
}
