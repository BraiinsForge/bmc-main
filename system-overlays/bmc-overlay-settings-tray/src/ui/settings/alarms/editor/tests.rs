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

use bmc_forge_ui::Theme;
use bmc_render::ui::{Node, interaction_keys};
use bmc_system_overlay::{Days, RingKind};

use super::wheel_keys::{
    HOUR_DOWN_KEY, HOUR_KEY, HOUR_UP_KEY, MINUTE_DOWN_KEY, MINUTE_KEY, MINUTE_UP_KEY,
};
use super::{
    CONFIRM_CANCEL_KEY, CONFIRM_DELETE_KEY, CONFIRM_OUTSIDE_KEY, DELETE_KEY, DISCARD_KEEP_KEY,
    DISCARD_KEY, EditorKind, EditorView, OVERWRITE_KEEP_KEY, OVERWRITE_KEY, QuestionView, SAVE_KEY,
    day_key,
};
use crate::alarm_editor::Draft;
use crate::ui::settings::RequestView;
use crate::ui::settings::alarms::{AlarmData, AlarmListView, Failure};
use crate::ui::settings::clock::{HourFormat, Weekday, time_label, weekday_label};
use crate::ui::settings::system::SystemView;
use crate::ui::settings::{
    Category, Connection, ForgeIcons, NetworkPage, ReconfigureHint, SettingsScreen,
};
use crate::ui::test_support::{answers, english, shows, texts};

const WEEKDAYS: Days = Weekday::WEEKDAYS;
const NOW: SystemTime = SystemTime::UNIX_EPOCH;

/// The alarms as they stand once bmc said the draft rings `minutes` from now.
fn draft_rings_in(minutes: u64) -> AlarmData {
    AlarmData {
        alarms: Some(Vec::new()),
        draft_ring: Some(NOW + Duration::from_mins(minutes)),
        now: NOW,
        ..AlarmData::default()
    }
}

fn alarms() -> AlarmData {
    draft_rings_in(9 * 60 + 30)
}

fn editor() -> EditorView {
    EditorView {
        kind: EditorKind::Existing,
        draft: Draft {
            hour: 6,
            minute: 30,
            days: WEEKDAYS,
        },
        next_ring: None,
        save: RequestView::Idle,
        question: None,
        pressed: None,
        roll: None,
    }
}

fn confirming(delete: RequestView<Failure>) -> EditorView {
    EditorView {
        question: Some(QuestionView::Delete(delete)),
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
        alarms,
        alarm_list: &AlarmListView::default(),
        editor: Some(editor),
        scenes: &crate::ui::settings::scenes::SceneData::default(),
        system: &SystemView::default(),
        confirm: None,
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
        kind: EditorKind::New,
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
        kind: EditorKind::New,
        ..editor()
    };
    assert!(answers(&screen(&new, &alarms()), DELETE_KEY));
}

#[test]
fn a_new_alarm_is_added_not_saved() {
    let new = EditorView {
        kind: EditorKind::New,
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
        kind: EditorKind::New,
        ..editor()
    };
    assert!(shows(&screen(&editor(), &alarms()), "Edit alarm"));
    assert!(shows(&screen(&new, &alarms()), "New alarm"));
}

#[test]
fn the_summary_counts_down_to_the_next_ring() {
    assert!(shows(&screen(&editor(), &alarms()), "Rings in 9h 30m"));
}

#[test]
fn a_ring_a_day_or_more_away_counts_days() {
    let a_day_on = draft_rings_in(33 * 60 + 30);
    assert!(shows(&screen(&editor(), &a_day_on), "Rings in 1d 9h"));
}

#[test]
fn an_alarm_on_no_day_rings_once() {
    let once = EditorView {
        draft: Draft {
            hour: 21,
            minute: 45,
            days: Days::empty(),
        },
        ..editor()
    };
    assert!(shows(
        &screen(&once, &draft_rings_in(45)),
        "Rings once, in 45m"
    ));
}

#[test]
fn no_summary_shows_before_bmc_says_when_the_draft_rings() {
    let unknown = AlarmData {
        draft_ring: None,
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
fn ringing_in(minutes: u64, kind: RingKind) -> EditorView {
    EditorView {
        next_ring: Some(bmc_system_overlay::AlarmNextRing {
            utc: alarms().now + Duration::from_secs(minutes * 60),
            weekday: bmc_system_overlay::Weekday::Thursday,
            kind,
        }),
        ..editor()
    }
}

#[test]
fn an_unchanged_alarm_counts_down_to_its_listed_ring() {
    let unknown = AlarmData {
        draft_ring: None,
        ..alarms()
    };
    let tree = screen(&ringing_in(120, RingKind::Scheduled), &unknown);
    assert!(shows(&tree, "Rings in 2h"), "{:?}", texts(&tree));
}

#[test]
fn a_ring_due_within_the_second_still_reads_a_minute_away() {
    let due = EditorView {
        next_ring: Some(bmc_system_overlay::AlarmNextRing {
            utc: alarms().now + Duration::from_millis(400),
            weekday: bmc_system_overlay::Weekday::Thursday,
            kind: RingKind::Scheduled,
        }),
        ..editor()
    };
    let tree = screen(&due, &alarms());
    assert!(shows(&tree, "Rings in 1m"), "{:?}", texts(&tree));
}

#[test]
fn an_unchanged_snoozed_alarm_says_it_is_snoozed() {
    let tree = screen(&ringing_in(4, RingKind::Snoozed), &alarms());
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
fn a_new_alarm_that_failed_says_it_was_not_added() {
    for (failure, text) in [
        (Failure::TooLong, "Adding took too long"),
        (Failure::Other, "Couldn't add the alarm"),
    ] {
        let failed = EditorView {
            kind: EditorKind::New,
            save: RequestView::Failed(failure),
            ..editor()
        };
        let tree = screen(&failed, &alarms());
        assert!(shows(&tree, text), "{failure:?}: {:?}", texts(&tree));
    }
}

#[test]
fn the_confirmation_asks_about_the_alarm_without_naming_it() {
    let intl = english();
    let behind = texts(&screen(&editor(), &alarms()));
    let tree = screen(&confirming(RequestView::Idle), &alarms());
    let added: Vec<_> = texts(&tree)
        .into_iter()
        .filter(|text| !behind.contains(text))
        .collect();
    let time = time_label(&intl, 6, 30, HourFormat::H24);
    let days = Weekday::ALL.map(|day| weekday_label(&intl, day));
    // Whole words: a two-letter day name such as "Th" hides inside other words.
    let names_the_alarm = |text: &str| {
        text.contains(&time)
            || text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| days.iter().any(|day| day == word))
    };

    assert!(
        answers(&tree, CONFIRM_DELETE_KEY)
            && answers(&tree, CONFIRM_CANCEL_KEY)
            && !answers(&tree, DISCARD_KEY),
        "the delete question, not another"
    );
    assert_eq!(
        added.len(),
        4,
        "the question, its text, Cancel and Delete, and no line for the alarm: {added:?}"
    );
    assert!(!added.iter().any(|text| names_the_alarm(text)), "{added:?}");
}

#[test]
fn the_overwrite_question_says_where_the_change_came_from() {
    let overwriting = EditorView {
        question: Some(QuestionView::Overwrite),
        ..editor()
    };
    let tree = screen(&overwriting, &alarms());
    assert!(shows(&tree, "Save anyway?"));
    assert!(shows(
        &tree,
        "This alarm was changed in the web app while you were editing it."
    ));
    let keys = interaction_keys(&tree);
    assert!(
        [OVERWRITE_KEEP_KEY, OVERWRITE_KEY]
            .iter()
            .all(|key| keys.iter().any(|found| found == key)),
        "{keys:?}"
    );
}

/// A tap answers to the region on top, the last in walk order:
/// the confirmation's scrim lies over every control of the editor.
#[test]
fn the_editor_under_the_confirmation_takes_no_touches() {
    let tree = screen(&confirming(RequestView::Idle), &alarms());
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
        let tree = screen(&confirming(RequestView::Failed(failure)), &alarms());
        assert!(shows(&tree, text), "{failure:?}: {:?}", texts(&tree));
        assert!(!shows(&tree, "This can't be undone."));
    }
}

#[test]
fn delete_reads_deleting_while_it_waits() {
    let tree = screen(&confirming(RequestView::Pending), &alarms());
    assert!(shows(&tree, "Deleting…"));
}
