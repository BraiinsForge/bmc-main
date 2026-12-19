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

use std::time::{Duration, Instant, SystemTime};

use bmc_forge_ui::time_wheel::{Arrow, Step, StepField};
use bmc_render::ui::TouchHit;
use bmc_system_overlay::{AlarmNextRing, Days, ListedAlarm, RingKind, TouchInput};

use super::{
    Action, AlarmEditor, Draft, HOLD_DELAY, PENDING_SHOWS_AFTER, REPEAT_EVERY, SETTLE_MS_MAX,
};
use crate::ui::settings::RequestView;
use crate::ui::settings::alarms::Failure;
use crate::ui::settings::alarms::editor::wheel_keys::{
    AM_KEY, HOUR_DOWN_KEY, HOUR_KEY, HOUR_UP_KEY, MINUTE_DOWN_KEY, MINUTE_KEY, MINUTE_UP_KEY,
    PM_KEY,
};
use crate::ui::settings::alarms::editor::{
    CLOSE_KEY, CONFIRM_CANCEL_KEY, CONFIRM_DELETE_KEY, CONFIRM_OUTSIDE_KEY, DELETE_KEY,
    DISCARD_KEEP_KEY, DISCARD_KEY, DISCARD_OUTSIDE_KEY, EditorKind, EditorView, OVERWRITE_KEEP_KEY,
    OVERWRITE_KEY, OVERWRITE_OUTSIDE_KEY, QuestionView, SAVE_KEY, day_key,
};
use crate::ui::settings::clock::Weekday;

const WEEKDAYS: Days = Weekday::WEEKDAYS;

/// Where the delete question `view` shows has got to, if it shows one.
fn confirm(view: &EditorView) -> Option<RequestView<Failure>> {
    match view.question {
        Some(QuestionView::Delete(delete)) => Some(delete),
        Some(QuestionView::Discard | QuestionView::Overwrite) | None => None,
    }
}

fn hit(y: f32) -> TouchHit {
    TouchHit {
        x: 92.0,
        y,
        width: 184.0,
        height: 184.0,
    }
}

fn tap(key: &str) -> TouchInput {
    TouchInput {
        click: Some((key.to_owned(), hit(10.0))),
        held: None,
        strokes: Vec::new(),
        arrived: true,
    }
}

fn held(key: &str, y: f32) -> TouchInput {
    TouchInput {
        click: None,
        held: Some((key.to_owned(), hit(y))),
        strokes: Vec::new(),
        arrived: true,
    }
}

fn tap_at(key: &str, y: f32) -> TouchInput {
    TouchInput {
        click: Some((key.to_owned(), hit(y))),
        held: None,
        strokes: Vec::new(),
        arrived: true,
    }
}

fn lift(key: &str) -> TouchInput {
    tap(key)
}

fn nothing() -> TouchInput {
    TouchInput {
        strokes: Vec::new(),
        arrived: true,
        ..TouchInput::default()
    }
}

fn alarm_at(hour: u32, minute: u32) -> ListedAlarm {
    ListedAlarm {
        id: "a1".to_owned(),
        hour,
        minute,
        days: WEEKDAYS,
        enabled: true,
        next_ring: None,
    }
}

fn alarm() -> ListedAlarm {
    alarm_at(6, 30)
}

fn editing() -> AlarmEditor {
    AlarmEditor::edit(&alarm())
}

/// The serial the tray sends each save or delete under, as `Alarms` hands it back to the editor.
const SERIAL: u32 = 7;

fn press(editor: &mut AlarmEditor, touches: &TouchInput, t: Instant) -> Option<Action> {
    let action = editor.on_touches(touches, t);
    match action {
        Some(Action::Save { .. }) => editor.saving(SERIAL, t),
        Some(Action::Delete(_)) => editor.deleting(SERIAL, t),
        Some(Action::Close) | None => {}
    }
    action
}

fn time(editor: &AlarmEditor, t: Instant) -> (u32, u32) {
    let draft = editor.view(t).draft;
    (draft.hour, draft.minute)
}

#[test]
fn a_new_alarm_starts_at_seven_ringing_once() {
    let t0 = Instant::now();
    let view = AlarmEditor::new_alarm().view(t0);
    assert_eq!(
        view.draft,
        Draft {
            hour: 7,
            minute: 0,
            days: Days::empty()
        }
    );
    assert_eq!(view.kind, EditorKind::New);
}

#[test]
fn saving_a_new_alarm_asks_for_one_without_an_id() {
    let t0 = Instant::now();
    let mut editor = AlarmEditor::new_alarm();
    assert_eq!(
        press(&mut editor, &tap(SAVE_KEY), t0),
        Some(Action::Save {
            id: None,
            hour: 7,
            minute: 0,
            days: Days::empty()
        })
    );
}

#[test]
fn saving_an_alarm_sends_the_edited_days_with_its_id() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(day_key(Weekday::Saturday)), t0);
    assert_eq!(
        press(&mut editor, &tap(SAVE_KEY), t0),
        Some(Action::Save {
            id: Some("a1".to_owned()),
            hour: 6,
            minute: 30,
            days: WEEKDAYS | Days::Saturday
        })
    );
}

#[test]
fn a_chip_tapped_twice_leaves_the_days_as_they_were() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(day_key(Weekday::Monday)), t0);
    press(&mut editor, &tap(day_key(Weekday::Monday)), t0);
    assert_eq!(editor.view(t0).draft.days, WEEKDAYS);
}

#[test]
fn close_asks_once_the_draft_was_touched_even_if_changed_back() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(AM_KEY), t0);
    assert_eq!(press(&mut editor, &tap(CLOSE_KEY), t0), None);
    assert_eq!(editor.view(t0).question, Some(QuestionView::Discard));
}

#[test]
fn close_leaves_an_unchanged_editor_at_once() {
    let mut editor = editing();
    assert_eq!(
        press(&mut editor, &tap(CLOSE_KEY), Instant::now()),
        Some(Action::Close)
    );
}

#[test]
fn close_asks_before_dropping_changes() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    assert_eq!(press(&mut editor, &tap(CLOSE_KEY), t0), None);
    assert_eq!(editor.view(t0).question, Some(QuestionView::Discard));
}

#[test]
fn discarding_closes_the_editor() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(CLOSE_KEY), t0);
    assert_eq!(
        press(&mut editor, &tap(DISCARD_KEY), t0),
        Some(Action::Close)
    );
}

#[test]
fn keep_editing_returns_to_the_changes() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(CLOSE_KEY), t0);
    press(&mut editor, &tap(DISCARD_KEEP_KEY), t0);
    let view = editor.view(t0);
    assert_eq!((view.question, view.draft.hour), (None, 18));
}

#[test]
fn a_tap_beside_the_discard_question_keeps_editing() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(CLOSE_KEY), t0);
    press(&mut editor, &tap(DISCARD_OUTSIDE_KEY), t0);
    assert_eq!(editor.view(t0).question, None);
}

#[test]
fn the_editor_under_the_discard_question_takes_no_touches() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(CLOSE_KEY), t0);
    assert_eq!(press(&mut editor, &tap(SAVE_KEY), t0), None);
    press(&mut editor, &tap(day_key(Weekday::Sunday)), t0);
    assert_eq!(editor.view(t0).draft.days, WEEKDAYS);
}

#[test]
fn pm_moves_a_morning_hour_past_noon_and_am_back() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    assert_eq!(editor.view(t0).draft.hour, 18);
    press(&mut editor, &tap(PM_KEY), t0);
    assert_eq!(editor.view(t0).draft.hour, 18, "already past noon");
    press(&mut editor, &tap(AM_KEY), t0);
    assert_eq!(editor.view(t0).draft.hour, 6);
}

#[test]
fn pm_during_an_hour_settle_moves_the_row_the_wheel_is_heading_for() {
    let t0 = Instant::now();
    let mut editor = editing();
    // A tap on the row under the middle scrolls the hour on to 7.
    press(&mut editor, &tap_at(HOUR_KEY, 108.0 + 72.0), t0);
    let soon = t0 + Duration::from_millis(100);
    press(&mut editor, &tap(PM_KEY), soon);
    let settled = soon + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    assert_eq!(time(&editor, settled), (19, 30));
}

#[test]
fn a_day_tapped_while_a_wheel_settles_stays_lit() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap_at(MINUTE_KEY, 108.0 + 72.0), t0);
    let soon = t0 + Duration::from_millis(10);
    press(&mut editor, &tap(day_key(Weekday::Sunday)), soon);
    let settled = soon + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    assert_eq!(editor.view(settled).draft.days, WEEKDAYS | Days::Sunday);
}

#[test]
fn a_tapped_arrow_steps_its_field_by_one() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(HOUR_UP_KEY), t0);
    press(&mut editor, &tap(MINUTE_DOWN_KEY), t0);
    assert_eq!(time(&editor, t0), (7, 29));
}

#[test]
fn the_hour_wraps_from_23_to_00() {
    let t0 = Instant::now();
    let mut editor = AlarmEditor::edit(&alarm_at(23, 0));
    press(&mut editor, &tap(HOUR_UP_KEY), t0);
    assert_eq!(time(&editor, t0), (0, 0));
}

#[test]
fn the_minute_carries_into_the_hour() {
    let t0 = Instant::now();
    let mut editor = AlarmEditor::edit(&alarm_at(6, 59));
    press(&mut editor, &tap(MINUTE_UP_KEY), t0);
    assert_eq!(time(&editor, t0), (7, 0));
}

#[test]
fn a_minute_stepped_back_from_midnight_carries_into_the_day_before() {
    let t0 = Instant::now();
    let mut editor = AlarmEditor::edit(&alarm_at(0, 0));
    press(&mut editor, &tap(MINUTE_DOWN_KEY), t0);
    assert_eq!(time(&editor, t0), (23, 59));
}

#[test]
fn a_minute_wheel_dragged_past_the_hour_moves_the_hour_with_it() {
    let t0 = Instant::now();
    let mut editor = AlarmEditor::edit(&alarm_at(6, 58));
    press(&mut editor, &held(MINUTE_KEY, 300.0), t0);
    // Three rows of 72 px up, and a little.
    press(&mut editor, &held(MINUTE_KEY, 300.0 - 222.0), t0);
    assert_eq!(time(&editor, t0), (7, 1));
}

#[test]
fn a_held_arrow_steps_once_and_repeats_only_after_the_delay() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_UP_KEY, 10.0), t0);
    let before_delay = t0 + HOLD_DELAY.saturating_sub(Duration::from_millis(1));
    press(&mut editor, &held(MINUTE_UP_KEY, 10.0), before_delay);
    assert_eq!(time(&editor, before_delay), (6, 31));
    let two_repeats = t0 + HOLD_DELAY + REPEAT_EVERY;
    press(&mut editor, &held(MINUTE_UP_KEY, 10.0), two_repeats);
    assert_eq!(time(&editor, two_repeats), (6, 33));
}

#[test]
fn a_long_hold_on_a_minute_arrow_jumps_by_fives() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_UP_KEY, 10.0), t0);
    // The press, then five single repeats: 31 to 36; the sixth repeat goes to the next five.
    let six_repeats = t0 + HOLD_DELAY + REPEAT_EVERY * 5;
    press(&mut editor, &held(MINUTE_UP_KEY, 10.0), six_repeats);
    assert_eq!(time(&editor, six_repeats), (6, 40));
}

#[test]
fn the_lift_that_ends_a_hold_steps_no_further() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(HOUR_DOWN_KEY, 10.0), t0);
    press(&mut editor, &lift(HOUR_DOWN_KEY), t0);
    assert_eq!(time(&editor, t0), (5, 30));
    assert_eq!(editor.view(t0).pressed, None);
}

#[test]
fn a_held_arrow_lights_up_and_asks_for_its_next_repeat() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(HOUR_UP_KEY, 10.0), t0);
    assert_eq!(
        editor.view(t0).pressed,
        Some(Arrow {
            field: StepField::Hour,
            step: Step::Up,
        })
    );
    assert_eq!(editor.next_frame(t0), Some(t0 + HOLD_DELAY));
}

#[test]
fn a_dragged_wheel_follows_the_finger_a_row_at_a_time() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_KEY, 300.0), t0);
    // Two rows of 72 px up, and a little.
    press(&mut editor, &held(MINUTE_KEY, 300.0 - 150.0), t0);
    let view = editor.view(t0);
    assert_eq!(view.draft.minute, 32);
    let roll = view.roll.expect("BUG: the wheel is between rows");
    assert!((roll.offset - 6.0).abs() < 0.01, "{}", roll.offset);
}

#[test]
fn a_released_wheel_settles_on_a_whole_row() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_KEY, 300.0), t0);
    let later = t0 + Duration::from_millis(500);
    press(&mut editor, &held(MINUTE_KEY, 300.0 - 100.0), later);
    // The finger rests, which sends no frames, and lifts a while later with no speed left.
    let still = later + Duration::from_millis(500);
    press(&mut editor, &nothing(), still);
    let settled = still + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    let view = editor.view(settled);
    assert_eq!((view.draft.minute, view.roll), (31, None));
}

#[test]
fn save_during_a_settle_saves_the_row_the_wheel_is_heading_for() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap_at(MINUTE_KEY, 108.0 + 72.0), t0);
    let soon = t0 + Duration::from_millis(10);
    let saved = press(&mut editor, &tap(SAVE_KEY), soon);
    assert!(
        matches!(saved, Some(Action::Save { minute: 31, .. })),
        "{saved:?}"
    );
    assert_eq!(
        editor.next_frame(soon),
        Some(soon + PENDING_SHOWS_AFTER),
        "no settle left asking for frames"
    );
}

#[test]
fn a_flick_coasts_a_dozen_rows_at_most() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_KEY, 300.0), t0);
    // 300 px in 10 ms, far faster than a finger.
    let flicked = t0 + Duration::from_millis(10);
    press(&mut editor, &held(MINUTE_KEY, 0.0), flicked);
    press(&mut editor, &nothing(), flicked);
    let settled = flicked + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    // Four rows dragged, twelve coasted: 30 + 16.
    assert_eq!(time(&editor, settled).1, 46);
}

/// The minute wheel flicked up from 30, and a moment a tenth of a second into its coast,
/// when the wheel is between two rows.
fn coasting(t0: Instant) -> (AlarmEditor, Instant) {
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_KEY, 300.0), t0);
    let flicked = t0 + Duration::from_millis(10);
    press(&mut editor, &held(MINUTE_KEY, 0.0), flicked);
    press(&mut editor, &nothing(), flicked);
    (editor, flicked + Duration::from_millis(100))
}

/// The minute and how far off it the wheel draws, as the user sees the wheel at `t`.
fn shown(editor: &AlarmEditor, t: Instant) -> (u32, f32) {
    let view = editor.view(t);
    (view.draft.minute, view.roll.map_or(0.0, |roll| roll.offset))
}

#[test]
fn a_finger_catching_a_coasting_wheel_holds_it_where_it_was() {
    let (mut wheel, caught) = coasting(Instant::now());
    press(&mut wheel, &nothing(), caught);
    let before = shown(&wheel, caught);
    press(&mut wheel, &held(MINUTE_KEY, 36.0), caught);
    assert_eq!(shown(&wheel, caught), before);
}

#[test]
fn a_wheel_caught_and_let_go_on_its_top_row_lands_on_the_nearest_row() {
    let (mut wheel, caught) = coasting(Instant::now());
    press(&mut wheel, &held(MINUTE_KEY, 36.0), caught);
    let lifted = caught + Duration::from_millis(50);
    press(&mut wheel, &lift(MINUTE_KEY), lifted);
    let settled = lifted + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut wheel, &nothing(), settled);
    // It lands where it was caught, 27 px on from 38, not on 37 under the finger.
    assert_eq!(time(&wheel, settled).1, 38);
}

#[test]
fn two_frames_a_moment_apart_keep_the_speed_measured_before() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &held(MINUTE_KEY, 300.0), t0);
    let later = t0 + Duration::from_millis(500);
    // 100 px in half a second: 200 px/s, a 65 px coast.
    press(&mut editor, &held(MINUTE_KEY, 200.0), later);
    // One pixel a millisecond on would read as 1000 px/s.
    let moment = later + Duration::from_millis(1);
    press(&mut editor, &held(MINUTE_KEY, 199.0), moment);
    press(&mut editor, &nothing(), moment);
    let settled = moment + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    // 101 px dragged and 65 coasted come to two rows.
    assert_eq!(time(&editor, settled).1, 32);
}

#[test]
fn an_edit_from_the_web_never_moves_the_wheel_a_finger_lifts_from() {
    let t0 = Instant::now();
    let mut editor = editing();
    // A finger resting on the row in the middle, which lifts with the wheel where it was.
    press(&mut editor, &held(MINUTE_KEY, 108.0), t0);
    editor.on_alarms(&[alarm_at(9, 0)]);
    press(&mut editor, &nothing(), t0);
    let settled = t0 + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    assert_eq!(time(&editor, settled), (6, 30));
}

#[test]
fn an_unchanged_editor_counts_down_to_bmcs_ring_and_a_changed_one_to_its_own() {
    let t0 = Instant::now();
    let ring = AlarmNextRing {
        utc: SystemTime::UNIX_EPOCH,
        weekday: bmc_system_overlay::Weekday::Monday,
        kind: RingKind::Scheduled,
    };
    let mut editor = AlarmEditor::edit(&ListedAlarm {
        next_ring: Some(ring),
        ..alarm()
    });
    assert_eq!(editor.view(t0).next_ring, Some(ring));
    press(&mut editor, &tap(HOUR_UP_KEY), t0);
    assert_eq!(editor.view(t0).next_ring, None);
}

#[test]
fn bmcs_new_ring_for_the_alarm_reaches_an_unchanged_editor() {
    let t0 = Instant::now();
    let mut editor = editing();
    let ring = AlarmNextRing {
        utc: SystemTime::UNIX_EPOCH,
        weekday: bmc_system_overlay::Weekday::Monday,
        kind: RingKind::Snoozed,
    };
    editor.on_alarms(&[ListedAlarm {
        next_ring: Some(ring),
        ..alarm()
    }]);
    assert_eq!(editor.view(t0).next_ring, Some(ring));
}

#[test]
fn a_tap_on_the_row_above_scrolls_the_wheel_back_one() {
    let t0 = Instant::now();
    let mut editor = editing();
    // Three rows, 72 px apart, around the middle of a 216 px wheel.
    press(&mut editor, &tap_at(MINUTE_KEY, 108.0 - 72.0), t0);
    let settled = t0 + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), settled);
    assert_eq!(time(&editor, settled), (6, 29));
}

#[test]
fn an_arrow_stops_a_settling_wheel_and_steps_from_where_it_got_to() {
    let t0 = Instant::now();
    let mut editor = editing();
    // A tap on the row under the middle scrolls one row on.
    press(&mut editor, &tap_at(MINUTE_KEY, 108.0 + 72.0), t0);
    let halfway = t0 + Duration::from_millis(150);
    press(&mut editor, &nothing(), halfway);
    let reached = time(&editor, halfway).1;
    press(&mut editor, &tap(MINUTE_UP_KEY), halfway);
    let after = halfway + Duration::from_secs_f32(SETTLE_MS_MAX / 1_000.0);
    press(&mut editor, &nothing(), after);
    assert_eq!(
        (time(&editor, after).1, editor.view(after).roll),
        (reached + 1, None)
    );
}

#[test]
fn save_reads_its_pending_label_only_after_300_ms() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(
        editor.view(t0 + Duration::from_millis(299)).save,
        RequestView::Idle
    );
    assert_eq!(
        editor.view(t0 + Duration::from_millis(300)).save,
        RequestView::Pending
    );
}

#[test]
fn a_frame_is_asked_for_when_the_pending_label_shows() {
    let t0 = Instant::now();
    let mut editor = editing();
    let sent = t0 + Duration::from_secs(1);
    press(&mut editor, &tap(SAVE_KEY), sent);
    assert_eq!(
        editor.next_frame(sent),
        Some(sent + Duration::from_millis(300))
    );
}

#[test]
fn touches_wait_while_the_save_is_out() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(press(&mut editor, &tap(CLOSE_KEY), t0), None);
}

#[test]
fn a_saved_alarm_closes_the_editor() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(editor.on_result(SERIAL, None), Some(Action::Close));
}

#[test]
fn a_failed_save_keeps_the_edits_and_says_so() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(editor.on_result(SERIAL, Some(Failure::NotScheduled)), None);
    let view = editor.view(t0);
    assert_eq!(
        (view.save, view.draft.hour),
        (RequestView::Failed(Failure::NotScheduled), 18)
    );
}

#[test]
fn saving_again_after_a_failure_clears_the_reason() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    editor.on_result(SERIAL, Some(Failure::Other));
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(editor.view(t0).save, RequestView::Idle);
}

#[test]
fn delete_asks_first() {
    let t0 = Instant::now();
    let mut editor = editing();
    assert_eq!(press(&mut editor, &tap(DELETE_KEY), t0), None);
    assert!(confirm(&editor.view(t0)).is_some());
}

#[test]
fn delete_discards_a_new_alarm_without_asking() {
    let t0 = Instant::now();
    let mut editor = AlarmEditor::new_alarm();
    press(&mut editor, &tap(PM_KEY), t0);
    assert_eq!(
        press(&mut editor, &tap(DELETE_KEY), t0),
        Some(Action::Close)
    );
}

#[test]
fn confirming_asks_to_delete_the_alarm() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(DELETE_KEY), t0);
    assert_eq!(
        press(&mut editor, &tap(CONFIRM_DELETE_KEY), t0),
        Some(Action::Delete("a1".to_owned()))
    );
}

#[test]
fn cancelling_the_confirmation_returns_to_the_editor() {
    let t0 = Instant::now();
    let mut editor = editing();
    for cancel in [CONFIRM_CANCEL_KEY, CONFIRM_OUTSIDE_KEY] {
        press(&mut editor, &tap(DELETE_KEY), t0);
        assert_eq!(press(&mut editor, &tap(cancel), t0), None);
        assert_eq!(confirm(&editor.view(t0)), None, "{cancel}");
    }
}

#[test]
fn the_editor_under_the_confirmation_takes_no_touches() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(DELETE_KEY), t0);
    assert_eq!(press(&mut editor, &tap(CLOSE_KEY), t0), None);
    assert!(confirm(&editor.view(t0)).is_some());
}

#[test]
fn a_deleted_alarm_closes_both_dialogs() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(DELETE_KEY), t0);
    press(&mut editor, &tap(CONFIRM_DELETE_KEY), t0);
    assert_eq!(editor.on_result(SERIAL, None), Some(Action::Close));
}

#[test]
fn a_failed_delete_keeps_the_confirmation_open_and_says_so() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(DELETE_KEY), t0);
    press(&mut editor, &tap(CONFIRM_DELETE_KEY), t0);
    assert_eq!(editor.on_result(SERIAL, Some(Failure::NotSaved)), None);
    assert_eq!(
        confirm(&editor.view(t0)),
        Some(RequestView::Failed(Failure::NotSaved)),
        "a failure keeps it open"
    );
}

#[test]
fn an_answer_to_another_editors_save_leaves_this_one_saving() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(editor.on_result(SERIAL + 1, None), None);
    assert_eq!(
        editor.view(t0 + PENDING_SHOWS_AFTER).save,
        RequestView::Pending
    );
}

#[test]
fn a_save_answered_late_after_it_failed_closes_the_editor() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    editor.on_result(SERIAL, Some(Failure::TooLong));
    assert_eq!(editor.on_result(SERIAL, None), Some(Action::Close));
}

#[test]
fn a_save_answered_late_after_more_edits_keeps_them_over_the_stored_alarm() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(SAVE_KEY), t0);
    editor.on_result(SERIAL, Some(Failure::TooLong));
    press(&mut editor, &tap(PM_KEY), t0);
    assert_eq!(editor.on_result(SERIAL, None), None);
    assert_eq!(
        editor.view(t0).save,
        RequestView::Idle,
        "the failure is gone"
    );
    assert_eq!(editor.view(t0).draft.hour, 18, "PM is still to be saved");
}

#[test]
fn an_edit_from_the_web_keeps_the_users_draft() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    let web = ListedAlarm {
        minute: 45,
        ..alarm()
    };
    assert_eq!(editor.on_alarms(&[web]), None);
    let draft = editor.view(t0).draft;
    assert_eq!((draft.hour, draft.minute), (18, 30));
}

#[test]
fn an_edit_from_the_web_leaves_an_untouched_editors_wheels_as_they_are() {
    let t0 = Instant::now();
    let mut editor = editing();
    editor.on_alarms(&[alarm_at(8, 0)]);
    assert_eq!(time(&editor, t0), (6, 30));
}

#[test]
fn an_untouched_editor_closes_at_once_after_an_edit_from_the_web() {
    let t0 = Instant::now();
    let mut editor = editing();
    editor.on_alarms(&[alarm_at(8, 0)]);
    assert_eq!(press(&mut editor, &tap(CLOSE_KEY), t0), Some(Action::Close));
}

/// The 06:30 alarm opened, PM tapped, the web app moving it to 08:00, and AM tapped back.
fn changed_back_after_a_web_edit(t0: Instant) -> AlarmEditor {
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    editor.on_alarms(&[alarm_at(8, 0)]);
    press(&mut editor, &tap(AM_KEY), t0);
    editor
}

#[test]
fn a_draft_changed_back_after_a_web_edit_asks_when_it_would_ring() {
    let t0 = Instant::now();
    let editor = changed_back_after_a_web_edit(t0);
    assert_eq!(
        editor
            .draft_without_ring(SystemTime::UNIX_EPOCH)
            .map(|draft| (draft.hour, draft.minute)),
        Some((6, 30))
    );
}

#[test]
fn a_draft_changed_back_after_a_web_edit_counts_down_to_no_listed_ring() {
    let t0 = Instant::now();
    let mut editor = changed_back_after_a_web_edit(t0);
    editor.on_alarms(&[ListedAlarm {
        next_ring: Some(AlarmNextRing {
            utc: SystemTime::UNIX_EPOCH,
            weekday: bmc_system_overlay::Weekday::Monday,
            kind: RingKind::Scheduled,
        }),
        ..alarm_at(8, 0)
    }]);
    assert_eq!(editor.view(t0).next_ring, None);
}

#[test]
fn save_after_a_web_edit_asks_before_replacing_it() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    editor.on_alarms(&[alarm_at(8, 0)]);
    assert_eq!(press(&mut editor, &tap(SAVE_KEY), t0), None);
    assert_eq!(editor.view(t0).question, Some(QuestionView::Overwrite));
}

#[test]
fn saving_anyway_saves_the_draft_over_the_web_edit() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    editor.on_alarms(&[alarm_at(8, 0)]);
    press(&mut editor, &tap(SAVE_KEY), t0);
    assert_eq!(
        press(&mut editor, &tap(OVERWRITE_KEY), t0),
        Some(Action::Save {
            id: Some("a1".to_owned()),
            hour: 18,
            minute: 30,
            days: WEEKDAYS
        })
    );
}

#[test]
fn keeping_on_editing_leaves_the_overwrite_question_without_saving() {
    let t0 = Instant::now();
    for keep in [OVERWRITE_KEEP_KEY, OVERWRITE_OUTSIDE_KEY] {
        let mut editor = editing();
        press(&mut editor, &tap(PM_KEY), t0);
        editor.on_alarms(&[alarm_at(8, 0)]);
        press(&mut editor, &tap(SAVE_KEY), t0);
        assert_eq!(press(&mut editor, &tap(keep), t0), None, "{keep}");
        assert_eq!(editor.view(t0).question, None, "{keep}");
    }
}

#[test]
fn a_web_edit_the_draft_already_matches_is_saved_without_asking() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    editor.on_alarms(&[alarm_at(18, 30)]);
    assert!(matches!(
        press(&mut editor, &tap(SAVE_KEY), t0),
        Some(Action::Save { .. })
    ));
}

#[test]
fn a_web_edit_listed_before_a_late_save_answer_still_asks() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(SAVE_KEY), t0);
    editor.on_result(SERIAL, Some(Failure::TooLong));
    press(&mut editor, &tap(MINUTE_UP_KEY), t0);
    editor.on_alarms(&[alarm_at(18, 30)]);
    editor.on_alarms(&[alarm_at(8, 0)]);
    editor.on_result(SERIAL, None);
    assert_eq!(press(&mut editor, &tap(SAVE_KEY), t0), None);
    assert_eq!(editor.view(t0).question, Some(QuestionView::Overwrite));
}

#[test]
fn the_editors_own_save_is_no_change_from_elsewhere() {
    let t0 = Instant::now();
    let mut editor = editing();
    press(&mut editor, &tap(PM_KEY), t0);
    press(&mut editor, &tap(SAVE_KEY), t0);
    editor.on_result(SERIAL, Some(Failure::TooLong));
    press(&mut editor, &tap(MINUTE_UP_KEY), t0);
    editor.on_result(SERIAL, None);
    editor.on_alarms(&[alarm_at(18, 30)]);
    assert!(matches!(
        press(&mut editor, &tap(SAVE_KEY), t0),
        Some(Action::Save { .. })
    ));
}

#[test]
fn the_alarm_vanishing_closes_the_editor() {
    let mut editor = editing();
    assert_eq!(editor.on_alarms(&[]), Some(Action::Close));
}

#[test]
fn a_new_alarm_ignores_the_list() {
    let mut editor = AlarmEditor::new_alarm();
    assert_eq!(editor.on_alarms(&[]), None);
}

/// The alarm as bmc lists it, ringing at `RING`.
fn editing_listed() -> AlarmEditor {
    AlarmEditor::edit(&ListedAlarm {
        next_ring: Some(AlarmNextRing {
            utc: RING,
            weekday: bmc_system_overlay::Weekday::Friday,
            kind: RingKind::Scheduled,
        }),
        ..alarm()
    })
}

const RING: SystemTime = SystemTime::UNIX_EPOCH;
const BEFORE_RING: Duration = Duration::from_secs(60);

#[test]
fn an_unchanged_alarm_needs_no_ring_beside_the_listed_one() {
    assert_eq!(
        editing_listed().draft_without_ring(RING - BEFORE_RING),
        None
    );
}

#[test]
fn a_changed_alarm_needs_a_ring_of_its_own() {
    let mut editor = editing_listed();
    press(&mut editor, &tap(PM_KEY), Instant::now());
    assert_eq!(
        editor
            .draft_without_ring(RING - BEFORE_RING)
            .map(|draft| draft.hour),
        Some(18)
    );
}

#[test]
fn a_listed_ring_that_is_over_is_asked_about_anew() {
    assert!(editing_listed().draft_without_ring(RING).is_some());
}
