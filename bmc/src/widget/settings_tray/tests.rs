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
use crate::compositor::testing::{RecordingCompositor, TrayAlarmBroadcast};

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

async fn answer(alarms: Option<&AlarmController>, edit: AlarmEdit) -> Vec<TrayAlarmBroadcast> {
    let compositor = RecordingCompositor::default();
    answer_alarm_edit(&compositor, alarms, TICKET, edit).await;
    compositor.tray_alarm_broadcasts()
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

    let told = answer(Some(&alarms), add_at_7()).await;

    let [
        TrayAlarmBroadcast::List { alarms: list, .. },
        TrayAlarmBroadcast::Result {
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

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_time_fails_and_adds_nothing() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;

    let told = answer(
        Some(&alarms),
        AlarmEdit::Add {
            hour: 24,
            minute: 0,
            days_mask: 0,
        },
    )
    .await;

    assert_eq!(
        told.last(),
        Some(&TrayAlarmBroadcast::Result {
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

    let told = answer(
        Some(&alarms),
        AlarmEdit::SetEnabled {
            id: id.clone(),
            enabled: false,
        },
    )
    .await;

    assert_eq!(
        told.last(),
        Some(&TrayAlarmBroadcast::Result {
            ticket: TICKET,
            outcome: AlarmOutcome::NotFound,
            id: Some(id),
        })
    );
}

#[tokio::test]
async fn a_device_without_alarms_answers_failed() {
    let told = answer(None, add_at_7()).await;

    assert_eq!(
        told,
        [TrayAlarmBroadcast::Result {
            ticket: TICKET,
            outcome: AlarmOutcome::Failed,
            id: None,
        }]
    );
}

fn draft_ring_of(alarms: Option<&AlarmController>, draft: AlarmDraft) -> Vec<TrayAlarmBroadcast> {
    let compositor = RecordingCompositor::default();
    answer_draft_ring(&compositor, alarms, TICKET, draft);
    compositor.tray_alarm_broadcasts()
}

/// The editor promises a ring and the list then counts down to one: they have to be the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_rings_when_the_alarm_saved_from_it_does() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;

    let told = draft_ring_of(
        Some(&alarms),
        AlarmDraft {
            hour: 7,
            minute: 0,
            days_mask: 0,
        },
    );

    let added = answer(Some(&alarms), add_at_7()).await;
    let [TrayAlarmBroadcast::List { alarms: list, .. }, ..] = added.as_slice() else {
        panic!("expected the list first, got {added:?}");
    };
    let listed = list[0].next_ring.map(|ring| ring.utc_seconds);
    assert!(listed.is_some(), "the added alarm must have a ring");
    assert_eq!(
        told,
        [TrayAlarmBroadcast::DraftRing {
            ticket: TICKET,
            ring_utc: listed,
        }]
    );
}

#[tokio::test]
async fn a_draft_on_a_device_without_alarms_never_rings() {
    let draft = AlarmDraft {
        hour: 7,
        minute: 0,
        days_mask: 0,
    };
    assert_eq!(
        draft_ring_of(None, draft),
        [TrayAlarmBroadcast::DraftRing {
            ticket: TICKET,
            ring_utc: None,
        }]
    );
}

/// The web app's edits reach the tray only through this feed.
#[tokio::test(flavor = "multi_thread")]
async fn the_feed_sends_the_tray_an_alarm_added_elsewhere() {
    let (_temp, _timezone, alarms) =
        crate::alarm::tests::supported_alarm_controller(bmc_platform::Product::Bmc100).await;
    let compositor = Arc::new(RecordingCompositor::default());
    let tray: Arc<dyn Compositor> = compositor.clone();
    start_settings_tray_feed(&tray, Some(alarms.clone()), None);

    let id = alarms
        .add_new(AlarmSchedule::from_parts(7, 0, 0).expect("BUG: valid test schedule"))
        .await
        .expect("BUG: add_new must succeed");

    let listed = || {
        compositor.tray_alarm_broadcasts().iter().any(|told| {
            matches!(told, TrayAlarmBroadcast::List { alarms, .. }
                if alarms.iter().any(|item| item.id == id.to_string()))
        })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !listed() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("BUG: the feed must send the tray the new alarm");
}

/// The tray words each refusal by its cause, so the cause has to survive the trip.
#[test]
fn a_refusal_carries_its_cause_to_the_tray() {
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
