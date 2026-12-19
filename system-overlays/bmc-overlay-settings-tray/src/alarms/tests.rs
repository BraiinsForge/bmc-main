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

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bmc_render::ui::TouchHit;
use bmc_system_overlay::{
    AlarmManagementRequest, AlarmOutcome, AlarmResult, Days, DraftRing, ListedAlarm, TouchInput,
};

use super::Alarms;
use crate::PENDING_SHOWS_AFTER;
use crate::alarm_list::{ADD_KEY, PAGE_SIZE, row_key, switch_key};
use crate::ui::settings::RequestView;
use crate::ui::settings::alarms::editor::{
    CONFIRM_DELETE_KEY, DELETE_KEY, EditorKind, SAVE_KEY, day_key,
};
use crate::ui::settings::alarms::{Failure, PendingSwitch};
use crate::ui::settings::clock::Weekday;

const HIT: TouchHit = TouchHit {
    x: 1.0,
    y: 1.0,
    width: 10.0,
    height: 10.0,
};

fn alarm(id: &str, hour: u32) -> ListedAlarm {
    ListedAlarm {
        id: id.to_owned(),
        hour,
        minute: 0,
        days: crate::ui::settings::clock::Weekday::WEEKDAYS,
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
fn listed(alarms: &[ListedAlarm]) -> Alarms {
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

fn serial_of(request: Option<&AlarmManagementRequest>) -> u32 {
    if let Some(
        AlarmManagementRequest::Add { serial, .. }
        | AlarmManagementRequest::Edit { serial, .. }
        | AlarmManagementRequest::SetEnabled { serial, .. }
        | AlarmManagementRequest::Remove { serial, .. },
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
        Some(AlarmManagementRequest::SetEnabled { id, enabled: false, .. }) if id == "a"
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
    assert_eq!(view.refused.len(), 1);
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
    assert_eq!(
        refused.first().map(|it| it.failure),
        Some(Failure::NotScheduled)
    );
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
    assert_eq!(
        view.refused.first().map(|it| it.failure),
        Some(Failure::TooLong)
    );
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
    assert!(view.refused.is_empty(), "{:?}", view.refused);
    assert_eq!(
        view.switching,
        [PendingSwitch {
            id: "a".to_owned(),
            enabled: true
        }]
    );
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
fn an_answer_later_than_the_tray_waits_for_settles_nothing() {
    let list = [alarm("a", 7)];
    let mut screens = listed(&list);
    let t0 = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a")), &list, t0);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, t0);
    screens.tick(t0 + super::REQUEST_TIMEOUT);
    let too_late = t0 + super::REQUEST_TIMEOUT + super::LATE_ANSWER_KEPT;
    screens.tick(too_late);

    screens.on_result(&added(serial_of(sent.as_ref()), "a"), &list, too_late);

    assert!(
        screens
            .editor_view(too_late)
            .is_some_and(|editor| editor.save == RequestView::Failed(Failure::TooLong)),
        "an answer in time would have closed the unchanged editor"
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
            .is_some_and(|editor| editor.kind == EditorKind::Existing)
    );
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    assert!(matches!(
        sent,
        Some(AlarmManagementRequest::Edit { id, hour: 7, .. }) if id == "a"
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
    let list: Vec<ListedAlarm> = (0..PAGE_SIZE)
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
        Some(AlarmManagementRequest::Add { hour: 7, .. })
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
        Some(AlarmManagementRequest::Remove { id, .. }) if id == "a"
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

/// Adds an alarm at the editor's own 07:00, returning its serial.
fn save_new(screens: &mut Alarms, now: Instant) -> u32 {
    let _ = screens.on_touches(&tap(ADD_KEY), &[], now);
    serial_of(screens.on_touches(&tap(SAVE_KEY), &[], now).as_ref())
}

fn added(serial: u32, id: &str) -> AlarmResult {
    result(serial, AlarmOutcome::Ok, Some(id))
}

fn takes_back(request: Option<&AlarmManagementRequest>, added: &str) -> bool {
    matches!(request, Some(AlarmManagementRequest::Remove { id, .. }) if id == added)
}

#[test]
fn saving_again_after_a_timeout_leaves_one_alarm() {
    let mut screens = listed(&[]);
    let t0 = Instant::now();
    let first = save_new(&mut screens, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);
    let second = serial_of(screens.on_touches(&tap(SAVE_KEY), &[], late).as_ref());

    let undo = screens.on_result(&added(first, "first"), &[], late);
    assert!(takes_back(undo.as_ref(), "first"), "{undo:?}");
    assert_eq!(
        screens.on_result(&added(second, "second"), &[], late),
        None,
        "the alarm of the second save stays"
    );
    assert!(screens.editor_view(late).is_none());
}

#[test]
fn an_alarm_the_user_was_told_failed_never_stays() {
    let mut screens = listed(&[]);
    let t0 = Instant::now();
    let serial = save_new(&mut screens, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);

    let undo = screens.on_result(&added(serial, "ghost"), &[], late);

    assert!(takes_back(undo.as_ref(), "ghost"), "{undo:?}");
    assert!(
        screens
            .editor_view(late)
            .is_some_and(|editor| editor.save == RequestView::Failed(Failure::TooLong)),
        "what the editor says still holds"
    );
}

#[test]
fn a_discarded_alarm_is_taken_back_however_late_it_is_added() {
    let mut screens = listed(&[]);
    let t0 = Instant::now();
    let serial = save_new(&mut screens, t0);
    screens.tick(t0 + super::REQUEST_TIMEOUT);
    screens.close_editor();
    let an_hour_on = t0 + Duration::from_hours(1);
    screens.tick(an_hour_on);

    let undo = screens.on_result(&added(serial, "ghost"), &[], an_hour_on);

    assert!(takes_back(undo.as_ref(), "ghost"), "{undo:?}");
}

#[test]
fn an_add_refused_after_its_timeout_leaves_nothing_to_take_back() {
    let mut screens = listed(&[]);
    let t0 = Instant::now();
    let serial = save_new(&mut screens, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);
    let refused = result(serial, AlarmOutcome::NotSaved, None);
    assert_eq!(screens.on_result(&refused, &[], late), None);
}

#[test]
fn an_alarm_whose_editor_went_before_any_failure_is_kept() {
    let mut screens = listed(&[]);
    let t0 = Instant::now();
    let serial = save_new(&mut screens, t0);
    // Another alarm ringing takes the screen, and the tray drops its editor.
    screens.close_editor();
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);
    assert_eq!(screens.on_result(&added(serial, "new"), &[], late), None);
}

/// One alarm more than a page holds, an hour apart from midnight.
fn two_pages() -> Vec<ListedAlarm> {
    (0..=PAGE_SIZE)
        .map(|hour| {
            alarm(
                &format!("a{hour}"),
                u32::try_from(hour).expect("BUG: a page holds a few alarms"),
            )
        })
        .collect()
}

#[test]
fn a_save_answered_after_its_editor_closed_leaves_the_list_where_it_is() {
    let list = two_pages();
    let mut screens = listed(&list);
    let t0 = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a0")), &list, t0);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, t0);
    let late = t0 + super::REQUEST_TIMEOUT;
    screens.tick(late);
    screens.close_editor();
    let _ = screens.on_touches(&tap(crate::alarm_list::PAGE_DOWN_KEY), &list, late);
    screens.on_result(&added(serial_of(sent.as_ref()), "a0"), &list, late);
    assert_eq!(screens.list_view(late).page, 1);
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
    let list = two_pages();
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(crate::alarm_list::PAGE_DOWN_KEY), &list, now);
    screens.start_over();
    assert_eq!(screens.list_view(now).page, 0);
}

#[test]
fn an_edit_answered_without_an_id_shows_the_page_of_the_alarm_it_edited() {
    let list = two_pages();
    let mut screens = listed(&list);
    let now = Instant::now();
    let _ = screens.on_touches(&tap(&row_key("a0")), &list, now);
    let sent = screens.on_touches(&tap(SAVE_KEY), &list, now);
    // Saved at a later hour than the rest, so it is the one on the second page.
    let mut moved = list.clone();
    moved[0].hour = 23;
    screens.on_result(
        &result(serial_of(sent.as_ref()), AlarmOutcome::Ok, None),
        &moved,
        now,
    );
    assert_eq!(screens.list_view(now).page, 1);
}

const WALL: SystemTime = UNIX_EPOCH;

fn answer_ring(
    screens: &mut Alarms,
    question: Option<&AlarmManagementRequest>,
    ring: Option<SystemTime>,
) {
    let Some(AlarmManagementRequest::QueryDraftRing { serial, .. }) = question else {
        panic!("not a question about a draft's ring: {question:?}");
    };
    screens.on_draft_ring(DraftRing {
        serial: *serial,
        ring,
    });
}

/// An editor on a new alarm whose ring bmc has said is an hour away.
fn with_known_ring(t0: Instant) -> Alarms {
    let mut screens = listed(&[]);
    let _ = screens.on_touches(&tap(ADD_KEY), &[], t0);
    let question = screens.ask_draft_ring(t0, WALL);
    answer_ring(
        &mut screens,
        question.as_ref(),
        Some(WALL + Duration::from_hours(1)),
    );
    screens
}

#[test]
fn the_ring_of_a_draft_bmc_answered_for_shows_and_is_not_asked_again() {
    let t0 = Instant::now();
    let mut screens = with_known_ring(t0);
    assert_eq!(screens.draft_ring(t0), Some(WALL + Duration::from_hours(1)));
    assert_eq!(screens.ask_draft_ring(t0, WALL), None);
}

#[test]
fn a_draft_changed_while_a_question_is_out_is_asked_about_once_it_is_answered() {
    let t0 = Instant::now();
    let mut screens = with_known_ring(t0);
    let _ = screens.on_touches(&tap(day_key(Weekday::Monday)), &[], t0);
    let about_monday = screens.ask_draft_ring(t0, WALL);
    let _ = screens.on_touches(&tap(day_key(Weekday::Tuesday)), &[], t0);
    assert_eq!(
        screens.ask_draft_ring(t0, WALL),
        None,
        "one question at a time"
    );
    answer_ring(&mut screens, about_monday.as_ref(), None);
    assert!(matches!(
        screens.ask_draft_ring(t0, WALL),
        Some(AlarmManagementRequest::QueryDraftRing {
            days,
            ..
        }) if days == Days::Monday | Days::Tuesday
    ));
}

#[test]
fn the_last_ring_stands_only_while_the_next_answer_is_due_any_moment() {
    let t0 = Instant::now();
    let mut screens = with_known_ring(t0);
    let _ = screens.on_touches(&tap(day_key(Weekday::Monday)), &[], t0);
    let _ = screens.ask_draft_ring(t0, WALL);
    assert!(screens.draft_ring(t0).is_some());
    assert_eq!(screens.draft_ring(t0 + PENDING_SHOWS_AFTER), None);
}

#[test]
fn a_question_bmc_never_answers_is_asked_again() {
    let t0 = Instant::now();
    let mut screens = listed(&[]);
    let _ = screens.on_touches(&tap(ADD_KEY), &[], t0);
    let _ = screens.ask_draft_ring(t0, WALL);
    let late = t0 + super::REQUEST_TIMEOUT;
    assert!(screens.ask_draft_ring(late, WALL).is_some());
}

#[test]
fn a_ring_that_is_over_is_asked_about_again() {
    let t0 = Instant::now();
    let mut screens = with_known_ring(t0);
    let at_the_ring = WALL + Duration::from_hours(1);
    assert!(screens.ask_draft_ring(t0, at_the_ring).is_some());
}

#[test]
fn a_draft_with_no_ring_is_not_asked_about_over_and_over() {
    let t0 = Instant::now();
    let mut screens = listed(&[]);
    let _ = screens.on_touches(&tap(ADD_KEY), &[], t0);
    let question = screens.ask_draft_ring(t0, WALL);
    answer_ring(&mut screens, question.as_ref(), None);
    assert_eq!(screens.ask_draft_ring(t0, WALL), None);
}

#[test]
fn a_new_time_zone_asks_about_the_draft_again() {
    let t0 = Instant::now();
    let mut screens = with_known_ring(t0);
    screens.on_time_zone();
    assert!(screens.ask_draft_ring(t0, WALL).is_some());
}

/// Other alarms do not move when the draft rings.
#[test]
fn a_new_list_asks_nothing_about_the_draft() {
    let t0 = Instant::now();
    let mut screens = with_known_ring(t0);
    screens.on_list(&[alarm("a", 7)]);
    assert_eq!(screens.ask_draft_ring(t0, WALL), None);
}

#[test]
fn an_answer_on_its_way_when_the_time_zone_changed_is_asked_for_again() {
    let t0 = Instant::now();
    let mut screens = listed(&[]);
    let _ = screens.on_touches(&tap(ADD_KEY), &[], t0);
    let question = screens.ask_draft_ring(t0, WALL);
    screens.on_time_zone();
    answer_ring(
        &mut screens,
        question.as_ref(),
        Some(WALL + Duration::from_hours(1)),
    );
    assert!(screens.ask_draft_ring(t0, WALL).is_some());
}
