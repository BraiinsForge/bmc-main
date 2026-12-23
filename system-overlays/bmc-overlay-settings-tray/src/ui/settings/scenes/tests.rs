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
use bmc_render::ui::Node;
use bmc_system_overlay::{ListedScene, ListedWidget, WidgetSize};

use super::{Refusal, RefusedSwitch, Reorder, SceneData, SceneListView};
use crate::scenes::switch_key;
use crate::ui::settings::alarms::{AlarmData, AlarmListView};
use crate::ui::settings::system::SystemView;
use crate::ui::settings::{
    Category, Connection, ForgeIcons, NetworkPage, ReconfigureHint, SettingsScreen,
};
use crate::ui::test_support::{answers, shows};

fn scene(id: &str, widgets: &[&str], enabled: bool) -> ListedScene {
    ListedScene {
        id: id.to_owned(),
        revision: 0,
        widgets: widgets
            .iter()
            .enumerate()
            .map(|(place, &name)| ListedWidget {
                id: format!("{id}-{place}"),
                widget_type: name.to_lowercase(),
                name: name.to_owned(),
                size: WidgetSize::Small,
                row: 0,
                col: u8::try_from(place).expect("BUG: a test scene holds a handful of widgets"),
            })
            .collect(),
        enabled,
        current: false,
    }
}

fn three() -> Vec<ListedScene> {
    vec![
        scene("a", &["Clock"], true),
        scene("b", &["Weather"], true),
        scene("c", &["Photo Frame"], false),
    ]
}

fn screen(scenes: Vec<ListedScene>, list: SceneListView) -> Node {
    let intl = bmc_intl::formatter(bmc_intl::Language::default());
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category: Category::Scenes,
        categories: Category::offered(true, true),
        icons: ForgeIcons::default(),
        press: None,
        network: NetworkPage {
            connection: Connection::Wifi(Some("Home")),
            ip: None,
            hostname: None,
            hint: ReconfigureHint::Rest,
        },
        product_name: None,
        alarms: &AlarmData::default(),
        alarm_list: &AlarmListView::default(),
        editor: None,
        scenes: &SceneData {
            installed: None,
            widget_room: None,
            editor: None,
            scenes: Some(scenes),
            list,
        },
        system: &SystemView::default(),
        confirm: None,
    }
    .view()
}

#[test]
fn a_long_widget_list_names_two_and_counts_the_rest() {
    let long = scene(
        "a",
        &["Clock", "Weather", "Bitcoin", "Formula 1", "Ticker"],
        true,
    );
    let tree = screen(vec![long], SceneListView::default());
    assert!(shows(&tree, "Clock, Weather +3 more"));
}

#[test]
fn the_scene_on_screen_carries_the_now_chip() {
    let mut scenes = three();
    scenes[1].current = true;
    assert!(shows(&screen(scenes, SceneListView::default()), "Now"));
}

#[test]
fn a_refused_switch_says_why_in_its_row() {
    let list = SceneListView {
        refused: vec![RefusedSwitch {
            id: "a".to_owned(),
            refusal: Refusal::Busy,
        }],
        ..SceneListView::default()
    };
    assert!(shows(&screen(three(), list), "Deck is busy, try again"));
}

#[test]
fn reorder_mode_hides_the_switches() {
    let list = SceneListView {
        reorder: Some(Reorder::default()),
        ..SceneListView::default()
    };
    assert!(!answers(&screen(three(), list), &switch_key("a")));
}

#[test]
fn the_summary_counts_the_scenes_in_rotation() {
    let tree = screen(three(), SceneListView::default());
    assert!(shows(&tree, "2 of 3 in rotation"));
}
