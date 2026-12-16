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

use super::super::*;

fn alarm(enabled: bool) -> AlarmData {
    AlarmData::new(
        enabled,
        String::new(),
        NaiveTime::from_hms_opt(0, 30, 0).expect("BUG: valid test time"),
        BTreeSet::new(),
        None,
        None,
    )
}

fn utc(text: &str) -> DateTime<Utc> {
    text.parse().expect("BUG: valid test instant")
}

#[test]
fn the_weekday_is_the_one_on_the_devices_clock() {
    let alarm = alarm(true);
    // Monday 23:30 UTC is already Tuesday 00:30 in Prague.
    let rings = HashMap::from([(
        alarm.id.clone(),
        UpcomingRing {
            at: utc("2026-12-07T23:30:00Z"),
            kind: RingKind::Scheduled,
        },
    )]);

    let list = alarm_list(vec![alarm], &rings, chrono_tz::Europe::Prague);

    assert_eq!(
        list[0].next_ring,
        Some(NextRing {
            at: utc("2026-12-07T23:30:00Z"),
            local_weekday: WeekDay::Tuesday,
            kind: RingKind::Scheduled,
        })
    );
}

#[test]
fn an_alarm_lists_only_its_own_ring() {
    let (mine, other) = (alarm(true), alarm(true));
    let rings = HashMap::from([(
        other.id.clone(),
        UpcomingRing {
            at: utc("2026-12-07T07:00:00Z"),
            kind: RingKind::Scheduled,
        },
    )]);

    let list = alarm_list(vec![mine], &rings, chrono_tz::Europe::Prague);

    assert_eq!(list[0].next_ring, None);
}

#[test]
fn a_pending_snooze_lists_as_snoozed() {
    let alarm = alarm(true);
    let rings = HashMap::from([(
        alarm.id.clone(),
        UpcomingRing {
            at: utc("2026-12-07T07:05:00Z"),
            kind: RingKind::Snoozed,
        },
    )]);

    let list = alarm_list(vec![alarm], &rings, chrono_tz::Europe::Prague);

    assert!(
        list[0]
            .next_ring
            .is_some_and(|ring| ring.kind == RingKind::Snoozed)
    );
}

/// A zone change also wakes the scheduler's own listener, which re-adds every job in the new zone.
/// Rings worked out before it has run are already the new zone's.
#[tokio::test]
async fn a_zone_change_moves_the_rings_before_the_scheduler_re_adds_its_jobs() {
    let fixture = super::AlarmFixture::new(bmc_platform::Product::Bmc100).await;
    let controller = fixture.supported_controller().await;
    let schedule = AlarmSchedule {
        time: NaiveTime::from_hms_opt(7, 0, 0).expect("BUG: valid test time"),
        repeat: BTreeSet::new(),
    };
    let id = controller
        .add_new(schedule.clone())
        .await
        .expect("BUG: adding a test alarm must succeed");
    let tokyo: Timezone = "Asia/Tokyo".parse().expect("BUG: Tokyo is a known zone");

    fixture
        .timezone_sender
        .send(tokyo)
        .expect("BUG: the scheduler holds a receiver");
    // Nothing has yielded since the send, so neither listener has run yet.
    controller.scheduler.recompute_next_alarm_time().await;

    let ring = controller.scheduler.next_rings_sender.borrow()[&id].at;
    assert_eq!(
        Some(ring),
        schedule.next_ring(&Utc::now().with_timezone(&chrono_tz::Asia::Tokyo))
    );
}

/// An NTP step after a boot on a drained RTC moves now past the rings worked out from the old clock.
#[tokio::test]
async fn a_clock_step_works_the_rings_out_again() {
    let fixture = super::AlarmFixture::new(bmc_platform::Product::Bmc100).await;
    let controller = fixture.supported_controller().await;
    let id = controller
        .add_new(AlarmSchedule {
            time: NaiveTime::from_hms_opt(7, 0, 0).expect("BUG: valid test time"),
            repeat: BTreeSet::new(),
        })
        .await
        .expect("BUG: adding a test alarm must succeed");
    let mut rings = controller.scheduler.next_rings_sender.subscribe();
    controller
        .scheduler
        .next_rings_sender
        .send_replace(HashMap::new());

    fixture.clock_steps.send_modify(|steps| *steps += 1);

    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        rings.wait_for(|rings| rings.contains_key(&id)),
    )
    .await
    .expect("BUG: a clock step must work the rings out again")
    .expect("BUG: the scheduler keeps its rings sender");
}
