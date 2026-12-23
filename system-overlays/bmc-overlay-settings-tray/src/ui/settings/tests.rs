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
use bmc_render::ui::{Node, SvgId, interaction_keys};
use bmc_system_overlay::RestartDeclined;

use super::RequestView;
use super::alarms::{AlarmData, AlarmListView};
use super::confirm::{CANCEL_KEY, CONFIRM_KEY, ConfirmView, Question};
use super::system::{RESTART_KEY, RestartHint, SystemView};
use super::{
    Category, Connection, ForgeIcons, NetworkPage, RECONFIGURE_KEY, ReconfigureHint, SettingsScreen,
};
use crate::ui::test_support::{answers, english, shows, texts};

fn network() -> NetworkPage<'static> {
    NetworkPage {
        connection: Connection::Wifi(Some("Home")),
        ip: Some("192.168.1.42"),
        hostname: Some("braiins-deck"),
        hint: ReconfigureHint::Rest,
    }
}

fn screen(category: Category, alarms: bool, network: NetworkPage<'_>) -> Node {
    screen_asking(category, alarms, network, None)
}

fn screen_asking(
    category: Category,
    alarms: bool,
    network: NetworkPage<'_>,
    confirm: Option<&ConfirmView>,
) -> Node {
    let intl = english();
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category,
        categories: Category::offered(alarms, true),
        icons: ForgeIcons::default(),
        press: None,
        network,
        product_name: Some("Braiins Deck"),
        alarms: &AlarmData::default(),
        alarm_list: &AlarmListView::default(),
        editor: None,
        scenes: &crate::ui::settings::scenes::SceneData::default(),
        system: &SystemView::default(),
        confirm,
    }
    .view()
}

/// The Settings page `question` belongs to, with it open at `answer`.
fn asking(question: Question, answer: RequestView<Option<String>>) -> Node {
    let confirm = ConfirmView { question, answer };
    screen_asking(question.category(), true, network(), Some(&confirm))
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
fn the_reconfigure_row_answers_a_tap() {
    let tree = screen(Category::Network, true, network());
    assert!(answers(&tree, RECONFIGURE_KEY));
}

#[test]
fn a_deck_that_cannot_start_setup_says_so() {
    let tree = screen(
        Category::Network,
        true,
        NetworkPage {
            hint: ReconfigureHint::Unavailable,
            ..network()
        },
    );
    assert!(shows(&tree, "Not available on this Deck"));
}

#[test]
fn running_setup_sends_the_owner_back_to_its_screen() {
    let tree = screen(
        Category::Network,
        true,
        NetworkPage {
            hint: ReconfigureHint::SetupRunning,
            ..network()
        },
    );
    assert!(shows(&tree, "Setup is on: close Settings to continue"));
}

fn system_page(system: &SystemView) -> Node {
    let intl = english();
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category: Category::System,
        categories: Category::offered(true, true),
        icons: ForgeIcons::default(),
        press: None,
        network: network(),
        product_name: Some("Braiins Deck"),
        alarms: &AlarmData::default(),
        alarm_list: &AlarmListView::default(),
        editor: None,
        scenes: &crate::ui::settings::scenes::SceneData::default(),
        system,
        confirm: None,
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
fn the_system_page_names_the_deck() {
    let tree = system_page(&SystemView::default());
    assert!(
        shows(&tree, "Braiins Deck"),
        "Braiins Deck missing from {:?}",
        texts(&tree)
    );
}

#[test]
fn the_restart_row_answers_a_tap() {
    let tree = system_page(&SystemView::default());
    assert!(answers(&tree, RESTART_KEY));
}

#[test]
fn a_confirmed_restart_says_the_deck_is_restarting() {
    let tree = system_page(&restart(RestartHint::Restarting));
    assert!(shows(&tree, "Restarting…"));
}

#[test]
fn a_declined_restart_gives_bmcs_reason() {
    let tree = system_page(&restart(RestartHint::Declined(RestartDeclined::Worded(
        "An upgrade is in progress".to_owned(),
    ))));
    assert!(shows(&tree, "Can't restart now: An upgrade is in progress"));
}

#[test]
fn a_failed_restart_asks_to_try_again() {
    let tree = system_page(&restart(RestartHint::Failed));
    assert!(shows(&tree, "Couldn't restart. Try again."));
}

#[test]
fn a_compositor_that_cannot_restart_says_so() {
    let tree = system_page(&restart(RestartHint::Unavailable));
    assert!(shows(&tree, "Not available on this Deck"));
}

#[test]
fn the_restart_question_says_what_will_happen() {
    let tree = asking(Question::Restart, RequestView::Idle);
    for text in [
        "Restart the Deck?",
        "The Deck will shut down and start again.",
    ] {
        assert!(shows(&tree, text), "{text} missing from {:?}", texts(&tree));
    }
}

#[test]
fn a_question_offers_its_action_and_a_way_out() {
    for question in [Question::Restart, Question::ReconfigureWifi] {
        let tree = asking(question, RequestView::Idle);
        for key in [CONFIRM_KEY, CANCEL_KEY] {
            assert!(answers(&tree, key), "{question:?} lacks {key}");
        }
    }
}

#[test]
fn a_question_shows_only_over_its_own_page() {
    let confirm = ConfirmView {
        question: Question::Restart,
        answer: RequestView::Idle,
    };
    let tree = screen_asking(Category::Network, true, network(), Some(&confirm));
    assert!(!answers(&tree, CONFIRM_KEY));
}

#[test]
fn a_confirmed_restart_says_so_on_its_button() {
    let tree = asking(Question::Restart, RequestView::Pending);
    assert!(shows(&tree, "Restarting…"));
}

#[test]
fn a_refused_restart_gives_bmcs_reason_in_the_question() {
    let tree = asking(
        Question::Restart,
        RequestView::Failed(Some("An upgrade is in progress".to_owned())),
    );
    assert!(shows(&tree, "Can't restart now: An upgrade is in progress"));
}

#[test]
fn a_restart_that_never_came_asks_to_try_again_in_the_question() {
    let tree = asking(Question::Restart, RequestView::Failed(None));
    assert!(shows(&tree, "Couldn't restart. Try again."));
}

#[test]
fn the_setup_question_says_where_setup_will_open() {
    let tree = asking(Question::ReconfigureWifi, RequestView::Idle);
    assert!(shows(
        &tree,
        "Wi-Fi setup will open on the screen, where you can choose another network."
    ));
}

#[test]
fn a_failed_setup_asks_to_try_again_in_the_question() {
    let tree = asking(Question::ReconfigureWifi, RequestView::Failed(None));
    assert!(shows(&tree, "Couldn't start Wi-Fi setup. Try again."));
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
