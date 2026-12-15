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
use bmc_forge_ui::Theme;
use bmc_forge_ui::toggle_tile::TileFeedback;
use bmc_render::ui::{Node, interaction_keys};

use super::wheel_keys::{
    HOUR_DOWN_KEY, HOUR_KEY, HOUR_UP_KEY, MINUTE_DOWN_KEY, MINUTE_KEY, MINUTE_UP_KEY,
};
use super::{
    CONFIRM_OUTSIDE_KEY, ConfirmView, DELETE_KEY, DISCARD_KEEP_KEY, DISCARD_KEY, EditorView,
    QuestionView, RequestView, SAVE_KEY, day_key,
};
use crate::alarm_editor::Draft;
use crate::ui::settings::alarms::{AlarmData, AlarmListView, Failure};
use crate::ui::settings::clock::Weekday;
use crate::ui::settings::system::SystemView;
use crate::ui::settings::{
    Category, Connection, ForgeIcons, NetworkPage, ReconfigureHint, SettingsScreen,
};
use crate::ui::test_support::{answers, english, shows, texts};

const WEEKDAYS: u8 = 0b001_1111;
const ONE_HOUR: i32 = 3_600;

/// Thursday 1 January 1970, 20:00 UTC, 21:00 on the device.
fn alarms() -> AlarmData {
    AlarmData {
        alarms: Some(Vec::new()),
        utc_offset: Some(ONE_HOUR),
        now: SystemTime::UNIX_EPOCH + Duration::from_hours(20),
        ..AlarmData::default()
    }
}

fn editor() -> EditorView {
    EditorView {
        existing: true,
        draft: Draft {
            hour: 6,
            minute: 30,
            days_mask: WEEKDAYS,
        },
        next_ring: None,
        save: RequestView::Idle,
        question: None,
        pressed: None,
        roll: None,
    }
}

fn confirming(days_mask: u8, delete: RequestView) -> EditorView {
    EditorView {
        question: Some(QuestionView::Delete(ConfirmView {
            alarm: Draft {
                days_mask,
                ..editor().draft
            },
            delete,
        })),
        ..editor()
    }
}

fn screen(editor: &EditorView, alarms: &AlarmData) -> Node {
    let intl = english();
    SettingsScreen {
        intl: &intl,
        theme: &Theme::default(),
        width: 1_280.0,
        height: 480.0,
        category: Category::Alarms,
        categories: Category::offered(true),
        icons: ForgeIcons::default(),
        press: None,
        network: NetworkPage {
            connection: Connection::Wifi(Some("Home")),
            ip: None,
            hostname: None,
            hint: ReconfigureHint::Rest,
            feedback: TileFeedback::default(),
        },
        system_version: None,
        product_name: None,
        alarms,
        alarm_list: &AlarmListView::default(),
        editor: Some(editor),
        system: &SystemView::default(),
    }
    .view()
}

#[test]
fn each_field_has_its_arrows_and_its_wheel() {
    let tree = screen(&editor(), &alarms());
    for key in [
        HOUR_UP_KEY,
        HOUR_KEY,
        HOUR_DOWN_KEY,
        MINUTE_UP_KEY,
        MINUTE_KEY,
        MINUTE_DOWN_KEY,
    ] {
        assert!(answers(&tree, key), "{key}");
    }
}

#[test]
fn the_discard_question_offers_to_keep_editing_or_discard() {
    let asking = EditorView {
        question: Some(QuestionView::Discard),
        ..editor()
    };
    let tree = screen(&asking, &alarms());
    assert!(shows(&tree, "Discard changes?"));
    assert!(answers(&tree, DISCARD_KEEP_KEY) && answers(&tree, DISCARD_KEY));
}

#[test]
fn the_discard_question_on_a_new_alarm_says_it_will_not_be_added() {
    let asking = EditorView {
        existing: false,
        question: Some(QuestionView::Discard),
        ..editor()
    };
    assert!(shows(
        &screen(&asking, &alarms()),
        "The new alarm won't be added."
    ));
}

#[test]
fn a_new_alarm_offers_delete_too() {
    let new = EditorView {
        existing: false,
        ..editor()
    };
    assert!(answers(&screen(&new, &alarms()), DELETE_KEY));
}

#[test]
fn a_new_alarm_is_added_not_saved() {
    let new = EditorView {
        existing: false,
        ..editor()
    };
    let tree = screen(&new, &alarms());
    assert!(
        shows(&tree, "Add") && !shows(&tree, "Save"),
        "{:?}",
        texts(&tree)
    );
}

#[test]
fn delete_is_an_icon_beside_save() {
    let tree = screen(&editor(), &alarms());
    assert!(answers(&tree, DELETE_KEY));
    assert!(
        !shows(&tree, "Delete"),
        "no word on the button: {:?}",
        texts(&tree)
    );
}

#[test]
fn the_title_says_whether_the_alarm_is_new() {
    let new = EditorView {
        existing: false,
        ..editor()
    };
    assert!(shows(&screen(&editor(), &alarms()), "Edit alarm"));
    assert!(shows(&screen(&new, &alarms()), "New alarm"));
}

#[test]
fn the_summary_counts_down_to_the_next_ring() {
    // Thursday 21:00 on the device; Friday 06:30 is 9 h 30 min away.
    assert!(shows(&screen(&editor(), &alarms()), "Rings in 9h 30m"));
}

#[test]
fn a_ring_a_day_or_more_away_counts_days() {
    // Thursday 21:00 on the device; Saturday 06:30 is a day and 9 h 30 min away.
    let weekend = EditorView {
        draft: Draft {
            days_mask: 0b110_0000,
            ..editor().draft
        },
        ..editor()
    };
    assert!(shows(&screen(&weekend, &alarms()), "Rings in 1d 9h"));
}

#[test]
fn an_alarm_on_no_day_rings_once() {
    let once = EditorView {
        draft: Draft {
            hour: 21,
            minute: 45,
            days_mask: 0,
        },
        ..editor()
    };
    assert!(shows(&screen(&once, &alarms()), "Rings once, in 45m"));
}

#[test]
fn no_summary_shows_before_the_device_reports_its_clock() {
    let unknown = AlarmData {
        utc_offset: None,
        ..alarms()
    };
    let tree = screen(&editor(), &unknown);
    assert!(
        !texts(&tree).iter().any(|text| text.starts_with("Rings")),
        "{:?}",
        texts(&tree)
    );
}

/// The alarm as saved rings `minutes` from the test's now, as bmc worked it out.
fn ringing_in(minutes: u64, snoozed: bool) -> EditorView {
    EditorView {
        next_ring: Some(bmc_system_overlay::AlarmNextRing {
            utc: alarms().now + Duration::from_secs(minutes * 60),
            weekday: bmc_system_overlay::Weekday::Thursday,
            snoozed,
        }),
        ..editor()
    }
}

#[test]
fn an_unchanged_alarm_counts_down_to_bmcs_ring_without_the_devices_clock() {
    let unknown = AlarmData {
        utc_offset: None,
        ..alarms()
    };
    let tree = screen(&ringing_in(120, false), &unknown);
    assert!(shows(&tree, "Rings in 2h"), "{:?}", texts(&tree));
}

#[test]
fn a_ring_due_within_the_second_still_reads_a_minute_away() {
    let due = EditorView {
        next_ring: Some(bmc_system_overlay::AlarmNextRing {
            utc: alarms().now + Duration::from_millis(400),
            weekday: bmc_system_overlay::Weekday::Thursday,
            snoozed: false,
        }),
        ..editor()
    };
    let tree = screen(&due, &alarms());
    assert!(shows(&tree, "Rings in 1m"), "{:?}", texts(&tree));
}

#[test]
fn an_unchanged_snoozed_alarm_says_it_is_snoozed() {
    let tree = screen(&ringing_in(4, true), &alarms());
    assert!(shows(&tree, "Snoozed · in 4m"), "{:?}", texts(&tree));
}

#[test]
fn the_chips_start_the_week_on_the_locales_first_day() {
    let sunday_first = AlarmData {
        first_day: Weekday::Sunday,
        ..alarms()
    };
    let keys = interaction_keys(&screen(&editor(), &sunday_first));
    let first_chip = keys
        .iter()
        .find(|key| Weekday::ALL.iter().any(|day| day_key(*day) == key.as_str()));
    assert_eq!(
        first_chip.map(String::as_str),
        Some(day_key(Weekday::Sunday))
    );
}

#[test]
fn save_reads_saving_while_it_waits() {
    let saving = EditorView {
        save: RequestView::Pending,
        ..editor()
    };
    assert!(shows(&screen(&saving, &alarms()), "Saving…"));
    assert!(!shows(&screen(&editor(), &alarms()), "Saving…"));
}

#[test]
fn a_failed_save_says_why() {
    for (failure, text) in [
        (Failure::NotSaved, "Couldn't store the alarm"),
        (Failure::NotScheduled, "Couldn't set the alarm to ring"),
        (Failure::TooLong, "Saving took too long"),
        (Failure::Other, "Couldn't save the alarm"),
    ] {
        let failed = EditorView {
            save: RequestView::Failed(failure),
            ..editor()
        };
        let tree = screen(&failed, &alarms());
        assert!(shows(&tree, text), "{failure:?}: {:?}", texts(&tree));
    }
}

#[test]
fn the_confirmation_names_the_alarm_and_its_days() {
    let tree = screen(&confirming(WEEKDAYS, RequestView::Idle), &alarms());
    assert!(shows(&tree, "Delete the 06:30 alarm?"));
    assert!(shows(&tree, "It rings on weekdays. This can't be undone."));
}

#[test]
fn the_confirmation_names_each_repeat_it_has_a_word_for() {
    for (days_mask, text) in [
        (0, "It rings once. This can't be undone."),
        (0b110_0000, "It rings at weekends. This can't be undone."),
        (0b111_1111, "It rings every day. This can't be undone."),
    ] {
        let tree = screen(&confirming(days_mask, RequestView::Idle), &alarms());
        assert!(shows(&tree, text), "{days_mask:b}: {:?}", texts(&tree));
    }
}

#[test]
fn the_confirmation_counts_other_days() {
    let tree = screen(&confirming(0b001_0101, RequestView::Idle), &alarms());
    assert!(shows(
        &tree,
        "It rings on 3 days a week. This can't be undone."
    ));
}

#[test]
fn the_confirmation_on_a_12_hour_clock_says_am() {
    let twelve = AlarmData {
        clock: HourFormat::H12,
        ..alarms()
    };
    let tree = screen(&confirming(WEEKDAYS, RequestView::Idle), &twelve);
    assert!(shows(&tree, "Delete the 6:30 AM alarm?"));
}

/// A tap answers to the region on top, the last in walk order:
/// the confirmation's scrim lies over every control of the editor.
#[test]
fn the_editor_under_the_confirmation_takes_no_touches() {
    let tree = screen(&confirming(WEEKDAYS, RequestView::Idle), &alarms());
    let keys = interaction_keys(&tree);
    let at = |key: &str| {
        keys.iter()
            .position(|found| found == key)
            .unwrap_or_else(|| panic!("BUG: the editor draws {key}"))
    };
    let scrim = at(CONFIRM_OUTSIDE_KEY);
    for key in [SAVE_KEY, HOUR_KEY, HOUR_UP_KEY] {
        assert!(at(key) < scrim, "{key} lies under the confirmation");
    }
}

#[test]
fn a_failed_delete_says_why_in_place_of_the_warning() {
    for (failure, text) in [
        (Failure::NotSaved, "Couldn't store the change. Try again."),
        (
            Failure::NotScheduled,
            "Couldn't take the alarm off. Try again.",
        ),
        (Failure::TooLong, "Deleting took too long. Try again."),
        (Failure::Other, "Couldn't delete the alarm. Try again."),
    ] {
        let tree = screen(
            &confirming(WEEKDAYS, RequestView::Failed(failure)),
            &alarms(),
        );
        assert!(shows(&tree, text), "{failure:?}: {:?}", texts(&tree));
        assert!(!shows(&tree, "It rings on weekdays. This can't be undone."));
    }
}

#[test]
fn delete_reads_deleting_while_it_waits() {
    let tree = screen(&confirming(WEEKDAYS, RequestView::Pending), &alarms());
    assert!(shows(&tree, "Deleting…"));
}
