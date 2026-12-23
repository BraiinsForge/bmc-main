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

use std::time::{Duration, SystemTime};

use crate::ui::settings::clock::HourFormat;
use bmc_forge_ui::{Availability, Theme};
use bmc_render::ui::{FontWeight, Node, TextStyle, interaction_keys};
use bmc_shared_utils::typography::NARROW_NBSP;
use bmc_system_overlay::{AlarmNextRing, Days, ListedAlarm, RingKind};

use super::{AlarmData, AlarmListView, Failure, PendingSwitch, RefusedSwitch};
use crate::alarm_list::{ADD_KEY, AlarmList, PAGE_DOWN_KEY, row_key, switch_key};
use crate::ui::settings::clock::Weekday;
use crate::ui::settings::system::SystemView;
use crate::ui::settings::{
    Category, Connection, ForgeIcons, NetworkPage, ReconfigureHint, SettingsScreen,
};
use crate::ui::test_support::{answers, paragraphs, shows, texts};

/// A Monday at 21:00 UTC.
const NOW_SECS: u64 = 1_765_227_600;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW_SECS)
}

fn alarm(id: &str, hour: u32, days: Days, enabled: bool) -> ListedAlarm {
    ListedAlarm {
        id: id.to_owned(),
        hour,
        minute: 0,
        days,
        enabled,
        next_ring: enabled.then(|| AlarmNextRing {
            utc: now() + Duration::from_secs(u64::from(hour) * 3_600 + 3 * 3_600),
            weekday: bmc_system_overlay::Weekday::Tuesday,
            kind: RingKind::Scheduled,
        }),
    }
}

fn data(alarms: Option<Vec<ListedAlarm>>) -> AlarmData {
    AlarmData {
        alarms,
        now: now(),
        ..AlarmData::default()
    }
}

fn screen(data: &AlarmData, list: &AlarmListView) -> Node {
    let intl = bmc_intl::formatter(bmc_intl::Language::default());
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category: Category::Alarms,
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
        alarms: data,
        alarm_list: list,
        editor: None,
        scenes: &crate::ui::settings::scenes::SceneData::default(),
        system: &SystemView::default(),
        confirm: None,
    }
    .view()
}

fn style_of(node: &Node, text: &str) -> TextStyle {
    paragraphs(node)
        .into_iter()
        .find(|(shown, _)| shown == text)
        .unwrap_or_else(|| panic!("BUG: {text:?} is on screen"))
        .1
}

fn three() -> Vec<ListedAlarm> {
    vec![
        alarm("weekdays", 6, Weekday::WEEKDAYS, true),
        alarm("once", 8, Days::empty(), true),
        alarm("weekend", 9, Weekday::WEEKENDS, false),
    ]
}

#[test]
fn rows_show_times_in_order_of_the_day() {
    let tree = screen(
        &data(Some(vec![
            // Listed, and named, against the order of the day.
            alarm("a-nine", 9, Days::Monday, true),
            alarm("b-six", 6, Days::Monday, true),
        ])),
        &AlarmListView::default(),
    );
    let times: Vec<String> = texts(&tree)
        .into_iter()
        .filter(|text| text.contains(':') && !text.starts_with("Next"))
        .collect();
    assert_eq!(times, ["06:00", "09:00"]);
}

#[test]
fn a_row_opens_its_alarm_and_its_switch_turns_it() {
    let tree = screen(&data(Some(three())), &AlarmListView::default());
    assert!(answers(&tree, &row_key("once")));
    assert!(answers(&tree, &switch_key("once")));
}

#[test]
fn an_alarm_with_no_days_rings_once() {
    let tree = screen(&data(Some(three())), &AlarmListView::default());
    assert!(shows(&tree, "Once"));
}

#[test]
fn the_week_starts_on_the_first_day_the_clock_is_set_to() {
    let alarms = data(Some(vec![alarm("a", 6, Weekday::WEEKDAYS, true)]));
    let sunday_first = AlarmData {
        first_day: Weekday::Sunday,
        ..alarms
    };
    let tree = screen(&sunday_first, &AlarmListView::default());
    let days: Vec<String> = texts(&tree)
        .into_iter()
        .filter(|text| text.len() == 2)
        .collect();
    assert_eq!(days, ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]);
}

#[test]
fn the_alarms_days_are_bold_and_the_rest_faint() {
    let tree = screen(
        &data(Some(vec![alarm("a", 6, Days::Monday, true)])),
        &AlarmListView::default(),
    );
    let scheme = Theme::default().scheme;
    let monday = style_of(&tree, "Mo");
    let tuesday = style_of(&tree, "Tu");
    assert_eq!(
        (monday.weight, monday.color),
        (FontWeight::BOLD, scheme.on_surface)
    );
    assert_eq!(tuesday.color, scheme.outline);
}

#[test]
fn an_enabled_alarm_says_when_it_rings() {
    let tree = screen(
        &data(Some(vec![alarm("a", 6, Days::Monday, true)])),
        &AlarmListView::default(),
    );
    assert!(shows(&tree, "in 9h"), "{:?}", texts(&tree));
}

#[test]
fn the_part_of_a_minute_left_counts_as_one() {
    let mut late = alarm("a", 6, Days::Monday, true);
    late.next_ring = Some(AlarmNextRing {
        utc: now() + Duration::from_mins(9 * 60 + 30),
        weekday: bmc_system_overlay::Weekday::Tuesday,
        kind: RingKind::Scheduled,
    });
    let half_a_minute_on = AlarmData {
        now: now() + Duration::from_secs(30),
        ..data(Some(vec![late]))
    };
    let tree = screen(&half_a_minute_on, &AlarmListView::default());
    assert!(shows(&tree, "in 9h 30m"), "{:?}", texts(&tree));
}

/// A snooze rings its length after the press, to the second, and the tray redraws as the minute turns:
/// counting by the clock keeps the row from reading a minute more than the clock shows.
#[test]
fn a_snooze_due_partway_through_a_minute_reads_as_the_clock_does() {
    let mut snoozed = alarm("a", 6, Days::Monday, true);
    snoozed.next_ring = Some(AlarmNextRing {
        utc: now() + Duration::from_secs(4 * 60 + 1),
        weekday: bmc_system_overlay::Weekday::Tuesday,
        kind: RingKind::Snoozed,
    });
    let tree = screen(&data(Some(vec![snoozed])), &AlarmListView::default());
    assert!(shows(&tree, "Snoozed · in 4m"), "{:?}", texts(&tree));
}

#[test]
fn an_off_alarm_is_dimmed_and_says_nothing_of_off() {
    let tree = screen(
        &data(Some(vec![alarm("a", 9, Days::Monday, false)])),
        &AlarmListView::default(),
    );
    let scheme = Theme::default().scheme;
    assert_eq!(
        style_of(&tree, "09:00").color,
        Availability::Disabled.paint(&scheme, scheme.on_surface)
    );
    assert!(!texts(&tree).iter().any(|text| text.starts_with("in ")));
    assert!(!shows(&tree, "Off"));
}

#[test]
fn a_switch_turned_off_here_dims_its_row_at_once() {
    let list = AlarmListView {
        switching: vec![PendingSwitch {
            id: "a".to_owned(),
            enabled: false,
        }],
        ..AlarmListView::default()
    };
    let tree = screen(&data(Some(vec![alarm("a", 6, Days::Monday, true)])), &list);
    let scheme = Theme::default().scheme;
    assert_eq!(
        style_of(&tree, "06:00").color,
        Availability::Disabled.paint(&scheme, scheme.on_surface)
    );
}

#[test]
fn a_refused_switch_says_so_in_place_of_the_next_ring() {
    let list = AlarmListView {
        refused: vec![RefusedSwitch {
            id: "a".to_owned(),
            enabled: false,
            failure: Failure::Other,
        }],
        ..AlarmListView::default()
    };
    let tree = screen(&data(Some(vec![alarm("a", 6, Days::Monday, true)])), &list);
    assert!(shows(&tree, "Couldn't turn off"));
    assert!(!shows(&tree, "in 9h"));
}

#[test]
fn a_refused_switch_says_why() {
    let note = |failure, enabled| {
        let list = AlarmListView {
            refused: vec![RefusedSwitch {
                id: "a".to_owned(),
                enabled,
                failure,
            }],
            ..AlarmListView::default()
        };
        let tree = screen(
            &data(Some(vec![alarm("a", 6, Days::Monday, !enabled)])),
            &list,
        );
        [
            "Couldn't save it",
            "Couldn't set it to ring",
            "Couldn't take it off",
            "Took too long",
        ]
        .into_iter()
        .find(|note| shows(&tree, note))
    };
    assert_eq!(
        [
            note(Failure::NotSaved, true),
            note(Failure::NotScheduled, true),
            note(Failure::NotScheduled, false),
            note(Failure::TooLong, false),
        ],
        [
            Some("Couldn't save it"),
            Some("Couldn't set it to ring"),
            Some("Couldn't take it off"),
            Some("Took too long"),
        ]
    );
}

#[test]
fn a_refusal_takes_the_days_place_until_it_goes() {
    let refused = |refused| AlarmListView {
        refused,
        ..AlarmListView::default()
    };
    let tree = |list: &AlarmListView| {
        screen(
            &data(Some(vec![alarm("a", 6, Weekday::WEEKDAYS, true)])),
            list,
        )
    };
    let flipped_back = tree(&refused(vec![RefusedSwitch {
        id: "a".to_owned(),
        enabled: false,
        failure: Failure::NotScheduled,
    }]));
    assert!(
        shows(&flipped_back, "Couldn't take it off") && !shows(&flipped_back, "Mo"),
        "{:?}",
        texts(&flipped_back)
    );
    assert!(shows(&tree(&refused(Vec::new())), "Mo"));
}

#[test]
fn four_alarms_fit_without_a_pager() {
    let alarms = (0..4).map(|hour| alarm(&format!("a{hour}"), hour, Days::Monday, true));
    let tree = screen(&data(Some(alarms.collect())), &AlarmListView::default());
    assert!(!answers(&tree, PAGE_DOWN_KEY));
}

#[test]
fn a_fifth_alarm_pages_the_list() {
    let alarms: Vec<ListedAlarm> = (0..5)
        .map(|hour| alarm(&format!("a{hour}"), hour, Days::Monday, true))
        .collect();
    let first = screen(&data(Some(alarms.clone())), &AlarmListView::default());
    let second = screen(
        &data(Some(alarms)),
        &AlarmListView {
            page: 1,
            ..AlarmListView::default()
        },
    );
    assert!(shows(&first, "1/2"));
    assert!(answers(&first, &row_key("a3")) && !answers(&first, &row_key("a4")));
    assert!(answers(&second, &row_key("a4")) && !answers(&second, &row_key("a3")));
}

#[test]
fn an_empty_list_offers_adding_in_the_page_not_the_header() {
    let tree = screen(&data(Some(Vec::new())), &AlarmListView::default());
    assert!(shows(&tree, "Add one here or in the web app."));
    assert_eq!(
        interaction_keys(&tree)
            .iter()
            .filter(|key| *key == ADD_KEY)
            .count(),
        1
    );
}

#[test]
fn nothing_shows_before_the_skeleton_is_due() {
    let tree = screen(&data(None), &AlarmListView::default());
    assert!(
        interaction_keys(&tree)
            .iter()
            .filter(|key| AlarmList::ripples(key))
            .all(|key| key == ADD_KEY),
        "only the disabled Add beside the title"
    );
    assert!(!shows(&tree, "Loading alarms…"));
}

#[test]
fn a_late_list_disables_adding_and_says_it_is_loading() {
    let tree = screen(
        &data(None),
        &AlarmListView {
            skeleton: true,
            ..AlarmListView::default()
        },
    );
    assert!(shows(&tree, "Loading alarms…"));
}

#[test]
fn the_summary_names_the_soonest_alarm_that_is_on() {
    let alarms = vec![
        alarm("later", 9, Days::Monday, true),
        alarm("sooner", 6, Days::Monday, true),
        alarm("off", 5, Days::Monday, false),
    ];
    let tree = screen(&data(Some(alarms)), &AlarmListView::default());
    assert!(shows(&tree, "Next: Tue, 06:00"), "{:?}", texts(&tree));
}

#[test]
fn the_summary_says_when_a_snooze_rings() {
    let mut snoozed = alarm("snoozed", 6, Days::Monday, true);
    snoozed.next_ring = Some(AlarmNextRing {
        utc: now() + Duration::from_mins(4),
        weekday: bmc_system_overlay::Weekday::Tuesday,
        kind: RingKind::Snoozed,
    });
    let alarms = vec![alarm("later", 9, Days::Monday, true), snoozed];
    let tree = screen(&data(Some(alarms)), &AlarmListView::default());
    assert_eq!(
        texts(&tree)
            .iter()
            .filter(|text| *text == "Snoozed · in 4m")
            .count(),
        2,
        "the snoozed row and the Alarms summary: {:?}",
        texts(&tree)
    );
}

#[test]
fn the_summary_follows_the_clock_s_12_hour_time() {
    let twelve = AlarmData {
        clock: HourFormat::H12,
        ..data(Some(vec![alarm("a", 18, Days::Monday, true)]))
    };
    let tree = screen(&twelve, &AlarmListView::default());
    assert!(
        shows(&tree, &format!("Next: Tue, 6:00{NARROW_NBSP}pm")),
        "{:?}",
        texts(&tree)
    );
}

#[test]
fn the_summary_says_when_every_alarm_is_off() {
    let tree = screen(
        &data(Some(vec![alarm("a", 6, Days::Monday, false)])),
        &AlarmListView::default(),
    );
    assert!(shows(&tree, "All alarms off"));
}

#[test]
fn an_alarm_just_turned_on_here_is_not_read_as_all_off() {
    let list = AlarmListView {
        switching: vec![PendingSwitch {
            id: "a".to_owned(),
            enabled: true,
        }],
        ..AlarmListView::default()
    };
    let tree = screen(&data(Some(vec![alarm("a", 6, Days::Monday, false)])), &list);
    assert!(!shows(&tree, "All alarms off"), "{:?}", texts(&tree));
}

#[test]
fn an_alarm_just_turned_off_here_leaves_the_summary_to_the_next_one_on() {
    let list = AlarmListView {
        switching: vec![PendingSwitch {
            id: "sooner".to_owned(),
            enabled: false,
        }],
        ..AlarmListView::default()
    };
    let alarms = vec![
        alarm("sooner", 6, Days::Monday, true),
        alarm("later", 9, Days::Monday, true),
    ];
    let tree = screen(&data(Some(alarms)), &list);
    assert!(shows(&tree, "Next: Tue, 09:00"), "{:?}", texts(&tree));
}

#[test]
fn an_alarm_just_turned_off_here_drops_its_next_ring() {
    let list = AlarmListView {
        switching: vec![PendingSwitch {
            id: "a".to_owned(),
            enabled: false,
        }],
        ..AlarmListView::default()
    };
    let tree = screen(&data(Some(vec![alarm("a", 6, Days::Monday, true)])), &list);
    assert!(!shows(&tree, "in 9h"), "{:?}", texts(&tree));
}

#[test]
fn the_summary_says_when_there_are_no_alarms() {
    let tree = screen(&data(Some(Vec::new())), &AlarmListView::default());
    assert_eq!(
        texts(&tree)
            .iter()
            .filter(|text| *text == "No alarms")
            .count(),
        2,
        "the column's summary and the page's title"
    );
}
