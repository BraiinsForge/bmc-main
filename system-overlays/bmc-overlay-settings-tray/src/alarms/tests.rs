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

use std::time::{Duration, Instant, UNIX_EPOCH};

use bmc_render::ui::TouchHit;
use bmc_system_overlay::{AlarmOutcome, AlarmResult, SettingsAlarm, SettingsRequest, TouchInput};

use super::Alarms;
use crate::alarm_list::{ADD_KEY, PAGE_SIZE, row_key, switch_key};
use crate::ui::settings::alarms::Failure;
use crate::ui::settings::alarms::editor::{CONFIRM_DELETE_KEY, DELETE_KEY, RequestView, SAVE_KEY};

const HIT: TouchHit = TouchHit {
    x: 1.0,
    y: 1.0,
    width: 10.0,
    height: 10.0,
};

fn alarm(id: &str, hour: u32) -> SettingsAlarm {
    SettingsAlarm {
        id: id.to_owned(),
        hour,
        minute: 0,
        days_mask: 0b1_1111,
        enabled: true,
        next_ring: None,
    }
}

fn tap(key: &str) -> TouchInput {
    TouchInput {
        click: Some((key.to_owned(), HIT)),
        held: None,
        strokes: Vec::new(),
        arrived: true,
    }
}

/// Alarms with the list `alarms` in, and `alarms` to hand to each touch.
fn listed(alarms: &[SettingsAlarm]) -> Alarms {
    let mut screens = Alarms::new(Instant::now());
    screens.on_list(alarms);
    screens
}

fn result(serial: u32, outcome: AlarmOutcome, id: Option<&str>) -> AlarmResult {
    AlarmResult {
        serial,
        outcome,
        id: id.map(str::to_owned),
    }
}

fn serial_of(request: Option<&SettingsRequest>) -> u32 {
    if let Some(
        SettingsRequest::AddAlarm { serial, .. }
        | SettingsRequest::EditAlarm { serial, .. }
        | SettingsRequest::SetAlarmEnabled { serial, .. }
        | SettingsRequest::RemoveAlarm { serial, .. },
    ) = request
    {
        *serial
    } else {
        panic!("not an alarm request: {request:?}")
    }
}

#[test]
fn a_switch_asks_bmc_to_turn_the_alarm_off() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let sent = screens.on_touches(&tap(&switch_key("a")), &list, Instant::now());
    assert!(matches!(
        sent,
        Some(SettingsRequest::SetAlarmEnabled { id, enabled: false, .. }) if id == "a"
    ));
}

#[test]
fn a_refused_switch_flips_back_and_says_so() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let sent = screens.on_touches(&tap(&switch_key("a")), &list, now);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Failed, None),
        &list,
        now,
    );
    let view = screens.list_view(now);
    assert!(view.refused.is_some());
    assert!(view.shows_on(&list[0]), "the switch is back on");
}

#[test]
fn a_refused_switch_carries_bmcs_cause() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let sent = screens.on_touches(&tap(&switch_key("a")), &list, now);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::NotScheduled, None),
        &list,
        now,
    );
    let refused = screens.list_view(now).refused;
    assert_eq!(refused.map(|it| it.failure), Some(Failure::NotScheduled));
}

#[test]
fn every_request_goes_out_under_a_serial_of_its_own() {
    let list = [alarm("a", 7), alarm("b", 8)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let first = screens.on_touches(&tap(&switch_key("a")), &list, now);
    let second = screens.on_touches(&tap(&switch_key("b")), &list, now);
    assert_ne!(serial_of(first.as_ref()), serial_of(second.as_ref()));
}

#[test]
fn an_answer_to_a_request_this_tray_did_not_send_changes_nothing() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    screens.on_result(&result(999, AlarmOutcome::Ok, None), &list, now);
    assert!(screens.editor_view(now).is_some(), "the save is still out");
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Ok, None),
        &list,
        now,
    );
    assert!(
        screens.editor_view(now).is_none(),
        "its own answer closes it"
    );
}

#[test]
fn a_switch_bmc_never_answers_flips_back_and_says_it_took_too_long() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let t0 = Instant::now();
    let _ = screens.on_touches(&tap(&switch_key("a")), &list, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);
    let view = screens.list_view(late);
    assert_eq!(view.refused.map(|it| it.failure), Some(Failure::TooLong));
    assert!(
        view.switching.is_empty(),
        "the switch is back as bmc listed it"
    );
}

#[test]
fn a_switch_turned_again_after_a_timeout_settles_on_its_own_answer() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let t0 = Instant::now();
    let _ = screens.on_touches(&tap(&switch_key("a")), &list, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);
    let again = screens.on_touches(&tap(&switch_key("a")), &list, late);
    screens.on_result(
        &result(serial_of(again.as_ref()), AlarmOutcome::Ok, None),
        &list,
        late,
    );
    assert!(screens.list_view(late).switching.is_empty());
}

#[test]
fn the_answer_to_a_switch_turned_again_since_settles_nothing() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let first = screens.on_touches(&tap(&switch_key("a")), &list, now);
    let _ = screens.on_touches(&tap(&switch_key("a")), &list, now);
    screens.on_result(
        &result(serial_of(first.as_ref()), AlarmOutcome::Failed, None),
        &list,
        now,
    );
    let view = screens.list_view(now);
    assert_eq!(view.refused, None);
    assert_eq!(view.switching, [("a".to_owned(), true)]);
}

#[test]
fn a_save_bmc_never_answers_fails_in_time() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let t0 = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, t0);
    let _ = screens.on_touches(&tap(SAVE_KEY), &list, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(t0 + super::REQUEST_TIMEOUT.saturating_sub(Duration::from_millis(1)));
    assert!(
        screens
            .editor_view(late)
            .is_some_and(|editor| editor.save == RequestView::Pending)
    );
    screens.tick(late);
    assert!(
        screens
            .editor_view(late)
            .is_some_and(|editor| editor.save == RequestView::Failed(Failure::TooLong))
    );
}

#[test]
fn off_the_alarms_page_only_the_minutes_turn_wakes_the_tray() {
    let screens = Alarms::new(Instant::now());
    let now = Instant::now();
    let wall = UNIX_EPOCH + Duration::from_secs(30);
    assert_eq!(
        screens.next_change(now, wall, false),
        Some(now + Duration::from_secs(30)),
        "the skeleton's timer waits for the page"
    );
}

#[test]
fn a_tapped_row_opens_its_editor_and_save_edits_that_alarm() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    assert!(
        screens
            .editor_view(now)
            .is_some_and(|editor| editor.existing)
    );
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    assert!(matches!(
        sent,
        Some(SettingsRequest::EditAlarm { id, hour: 7, .. }) if id == "a"
    ));
}

#[test]
fn a_saved_alarm_closes_the_editor() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Ok, Some("a")),
        &list,
        now,
    );
    assert!(screens.editor_view(now).is_none());
}

#[test]
fn an_alarm_gone_while_its_save_was_out_closes_the_editor() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::NotFound, None),
        &[],
        now,
    );
    assert!(screens.editor_view(now).is_none());
}

#[test]
fn a_new_alarm_lands_on_the_page_that_shows_it() {
    let list: Vec<SettingsAlarm> = (0..PAGE_SIZE)
        .map(|hour| {
            alarm(
                &format!("a{hour}"),
                u32::try_from(hour).expect("BUG: a page holds a few alarms"),
            )
        })
        .collect();
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(ADD_KEY), &list, now);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    assert!(matches!(
        sent,
        Some(SettingsRequest::AddAlarm { hour: 7, .. })
    ));
    let mut with_new = list.clone();
    with_new.push(alarm("new", 7));
    screens.on_list(&with_new);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Ok, Some("new")),
        &with_new,
        now,
    );
    assert_eq!(screens.list_view(now).page, 1);
}

#[test]
fn a_confirmed_delete_removes_the_alarm() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    let _ = screens.on_touches(&tap(DELETE_KEY), &list, now);
    let sent = screens.on_touches(&tap(CONFIRM_DELETE_KEY), &list, now);
    assert!(matches!(
        sent,
        Some(SettingsRequest::RemoveAlarm { id, .. }) if id == "a"
    ));
}

#[test]
fn the_alarm_vanishing_closes_its_editor() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    screens.on_list(&[]);
    assert!(screens.editor_view(now).is_none());
}

#[test]
fn an_answer_for_an_editor_closed_meanwhile_leaves_the_next_one_saving() {
    let list = [alarm("a", 7), alarm("b", 8)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, now);
    let first = screens.on_touches(&tap(SAVE_KEY), &list, now);
    screens.close_editor();
    let _ = screens.on_touches(&tap(&row_key("b")), &list, now);
    let _ = screens.on_touches(&tap(SAVE_KEY), &list, now);
    screens.on_result(
        &result(serial_of(first.as_ref()), AlarmOutcome::Ok, Some("a")),
        &list,
        now,
    );
    let later = now + Duration::from_secs(1);
    assert!(
        screens
            .editor_view(later)
            .is_some_and(|editor| editor.save == RequestView::Pending)
    );
}

#[test]
fn an_alarm_added_after_its_save_timed_out_closes_the_editor() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let t0 = Instant::now();
    let _ = screens.on_touches(&tap(ADD_KEY), &list, t0);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, t0);
    let late = t0 + super::REQUEST_TIMEOUT + Duration::from_secs(1);
    screens.tick(late);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Ok, Some("new")),
        &list,
        late,
    );
    assert!(screens.editor_view(late).is_none());
}

#[test]
fn off_the_alarms_page_a_switchs_deadline_still_wakes_the_tray() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&switch_key("a")), &list, now);
    // On the minute, so the next turn is a whole minute away.
    let wall = UNIX_EPOCH + Duration::from_secs(60);
    assert_eq!(
        screens.next_change(now, wall, false),
        Some(now + super::REQUEST_TIMEOUT)
    );
}

#[test]
fn a_new_visit_starts_the_list_on_its_first_page() {
    let list: Vec<SettingsAlarm> = (0..=PAGE_SIZE)
        .map(|hour| {
            alarm(
                &format!("a{hour}"),
                u32::try_from(hour).expect("BUG: a page holds a few alarms"),
            )
        })
        .collect();
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(crate::alarm_list::PAGE_DOWN_KEY), &list, now);
    screens.start_over();
    assert_eq!(screens.list_view(now).page, 0);
}

#[test]
fn an_edit_answered_without_an_id_shows_the_page_of_the_alarm_it_edited() {
    let list: Vec<SettingsAlarm> = (0..=PAGE_SIZE)
        .map(|hour| {
            alarm(
                &format!("a{hour}"),
                u32::try_from(hour).expect("BUG: a page holds a few alarms"),
            )
        })
        .collect();
    let mut screens = listed(&list);
    let now = Instant::now();
    let last = format!("a{PAGE_SIZE}");
    let _ = screens.on_touches(&tap(crate::alarm_list::PAGE_DOWN_KEY), &list, now);
    let _ = screens.on_touches(&tap(&row_key(&last)), &list, now);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    // Back on the first page by the time bmc answers.
    screens.close_editor();
    let _ = screens.on_touches(&tap(crate::alarm_list::PAGE_UP_KEY), &list, now);
    assert_eq!(screens.list_view(now).page, 0);
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Ok, None),
        &list,
        now,
    );
    assert_eq!(screens.list_view(now).page, 1);
}
