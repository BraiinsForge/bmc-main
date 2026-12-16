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

use std::collections::BTreeSet;
use std::time::Duration;

use bmc_shared_time::time::WeekDay;
use chrono::NaiveTime;

use super::*;
use crate::alarm::NextRing;
use crate::compositor::AlarmTicket;
use crate::compositor::testing::{AlarmBroadcast, RecordingCompositor};

const TICKET: AlarmTicket = AlarmTicket(7);

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().expect("BUG: valid test instant")
}

#[test]
fn a_listed_alarm_carries_its_ring_in_protocol_numbers() {
    let id = AlarmId::generate();
    let entry = AlarmListEntry {
        id: id.clone(),
        schedule: AlarmSchedule {
            time: NaiveTime::from_hms_opt(6, 45, 0).expect("BUG: valid test time"),
            repeat: BTreeSet::from([WeekDay::Saturday, WeekDay::Sunday]),
        },
        enabled: true,
        next_ring: Some(NextRing {
            at: utc("2026-12-12T05:45:00Z"),
            local_weekday: WeekDay::Saturday,
            snoozed: true,
        }),
    };

    assert_eq!(
        list_items(&[entry]),
        [AlarmListItem {
            id: id.to_string(),
            hour: 6,
            minute: 45,
            days_mask: 0b110_0000,
            enabled: true,
            next_ring: Some(AlarmNextRing {
                utc_seconds: u32::try_from(utc("2026-12-12T05:45:00Z").timestamp())
                    .expect("BUG: a 2026 instant fits in u32 seconds"),
                weekday: 6,
                snoozed: true,
            }),
        }]
    );
}

/// What the display is told once `command` is answered, its list up to date until then.
async fn told_for(
    alarms: &AlarmController,
    command: AlarmManagementCommand,
) -> Vec<AlarmBroadcast> {
    let compositor = RecordingCompositor::default();
    let mut list = alarms.subscribe_alarm_list();
    answer(&compositor, alarms, &mut list, command).await;
    compositor.alarm_broadcasts()
}

async fn told_for_edit(alarms: &AlarmController, edit: AlarmEdit) -> Vec<AlarmBroadcast> {
    let ticket = TICKET;
    told_for(alarms, AlarmManagementCommand::Edit { ticket, edit }).await
}

fn add_at_7() -> AlarmEdit {
    AlarmEdit::Add {
        hour: 7,
        minute: 0,
        days_mask: 0,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_added_alarm_is_listed_before_the_answer_names_it() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;

    let told = told_for_edit(&alarms, add_at_7()).await;

    let [
        AlarmBroadcast::List(list),
        AlarmBroadcast::Result {
            ticket: TICKET,
            outcome: AlarmOutcome::Ok,
            id: Some(id),
        },
    ] = told.as_slice()
    else {
        panic!("expected the list, then an Ok naming the new alarm; got {told:?}");
    };
    assert!(
        list.iter().any(|item| item.id == *id),
        "the list sent ahead of the answer must hold the new alarm"
    );
}

/// The task's own watch must not repeat the list its answer already sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_sent_ahead_of_an_answer_counts_as_sent() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;
    let compositor = RecordingCompositor::default();
    let mut list = alarms.subscribe_alarm_list();
    let command = AlarmManagementCommand::Edit {
        ticket: TICKET,
        edit: add_at_7(),
    };

    answer(&compositor, &alarms, &mut list, command).await;

    assert!(matches!(list.has_changed(), Ok(false)));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_time_fails_and_adds_nothing() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;

    let told = told_for_edit(
        &alarms,
        AlarmEdit::Add {
            hour: 24,
            minute: 0,
            days_mask: 0,
        },
    )
    .await;

    assert_eq!(
        told.last(),
        Some(&AlarmBroadcast::Result {
            ticket: TICKET,
            outcome: AlarmOutcome::Failed,
            id: None,
        })
    );
    assert!(alarms.alarms().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_a_missing_alarm_is_not_found() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;
    let id = AlarmId::generate().to_string();

    let told = told_for_edit(
        &alarms,
        AlarmEdit::SetEnabled {
            id: id.clone(),
            enabled: false,
        },
    )
    .await;

    assert_eq!(
        told.last(),
        Some(&AlarmBroadcast::Result {
            ticket: TICKET,
            outcome: AlarmOutcome::NotFound,
            id: Some(id),
        })
    );
}

/// The editor promises a ring and the list then counts down to one: they have to be the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_rings_when_the_alarm_saved_from_it_does() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;

    let question = AlarmManagementCommand::QueryDraftRing {
        ticket: TICKET,
        draft: AlarmDraft {
            hour: 7,
            minute: 0,
            days_mask: 0,
        },
    };
    let told = told_for(&alarms, question).await;

    let added = told_for_edit(&alarms, add_at_7()).await;
    let [AlarmBroadcast::List(list), ..] = added.as_slice() else {
        panic!("expected the list first, got {added:?}");
    };
    let listed = list[0].next_ring.map(|ring| ring.utc_seconds);
    assert!(listed.is_some(), "the added alarm must have a ring");
    assert_eq!(
        told,
        [AlarmBroadcast::DraftRing {
            ticket: TICKET,
            ring_utc: listed,
        }]
    );
}

/// Waits until what the display was told satisfies `done`.
async fn wait_until_told(
    compositor: &RecordingCompositor,
    done: impl Fn(&[AlarmBroadcast]) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !done(&compositor.alarm_broadcasts()) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "timed out; the display was told {:?}",
            compositor.alarm_broadcasts()
        )
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_through_the_running_task_lists_the_change_once_then_answers() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;
    let compositor = Arc::new(RecordingCompositor::default());
    spawn_alarm_management(compositor.clone(), alarms);
    wait_until_told(&compositor, |told| !told.is_empty()).await;

    compositor.request_alarm_management(AlarmManagementCommand::Edit {
        ticket: TICKET,
        edit: add_at_7(),
    });
    wait_until_told(&compositor, |told| {
        matches!(told.last(), Some(AlarmBroadcast::Result { .. }))
    })
    .await;
    // Room for the task's watch to send the list a second time.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let told = compositor.alarm_broadcasts();
    let [
        AlarmBroadcast::List(before),
        AlarmBroadcast::List(after),
        AlarmBroadcast::Result {
            outcome: AlarmOutcome::Ok,
            ..
        },
    ] = told.as_slice()
    else {
        panic!("expected the first list, the changed one, then an Ok; got {told:?}");
    };
    assert_eq!((before.len(), after.len()), (0, 1));
}

/// The web app's edits reach the display only this way.
#[tokio::test(flavor = "multi_thread")]
async fn an_alarm_added_elsewhere_is_listed() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;
    let compositor = Arc::new(RecordingCompositor::default());
    spawn_alarm_management(compositor.clone(), alarms.clone());

    let id = alarms
        .add_new(AlarmSchedule::from_parts(7, 0, 0).expect("BUG: valid test schedule"))
        .await
        .expect("BUG: add_new must succeed");

    wait_until_told(&compositor, |told| {
        told.iter().any(|told| {
            matches!(told, AlarmBroadcast::List(list)
                if list.iter().any(|item| item.id == id.to_string()))
        })
    })
    .await;
}

/// An overlay words each refusal by its cause, so the cause has to survive the trip.
#[test]
fn a_refusal_carries_its_cause_to_the_display() {
    assert_eq!(
        [
            outcome_of(&AlarmError::SyncToStorage),
            outcome_of(&AlarmError::ScheduleAlarm),
            outcome_of(&AlarmError::RemoveAlarm),
            outcome_of(&AlarmError::NotFound),
        ],
        [
            AlarmOutcome::NotSaved,
            AlarmOutcome::NotScheduled,
            AlarmOutcome::NotScheduled,
            AlarmOutcome::NotFound,
        ]
    );
}
