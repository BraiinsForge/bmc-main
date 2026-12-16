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

// Tests that pin the full contract of `recompute_and_broadcast_next_alarm`
// — across no alarms, a scheduled one, the zone and the snooze merge —
// so the next refactor can't silently drop a branch.
mod recompute {
    use std::str::FromStr;

    use bmc_scheduler::{
        Cron, JobScheduler,
        scheduler::{JobConfig, Schedule, Task},
    };
    use chrono::{DateTime, Utc};
    use tempfile::TempDir;

    use super::*;

    const NOON: &str = "0 0 12 * * *";

    fn noon_daily() -> AlarmSchedule {
        AlarmSchedule {
            time: NaiveTime::from_hms_opt(12, 0, 0).expect("BUG: noon is a time of day"),
            repeat: BTreeSet::new(),
        }
    }

    fn scheduled(name: &str) -> ScheduledAlarm {
        ScheduledAlarm {
            job_id: Uuid::new_v4(),
            name: name.to_owned(),
            schedule: noon_daily(),
        }
    }

    /// When a noon alarm set at `now` rings in UTC.
    fn noon_after(now: DateTime<Utc>) -> DateTime<Utc> {
        noon_daily()
            .next_ring(&now)
            .expect("BUG: a daily alarm always rings again")
    }

    fn pending_snooze(fire_at_utc_ms: i64, name: &str) -> PendingSnooze {
        PendingSnooze {
            cancel: CancellationToken::new(),
            fire_at_utc_ms,
            name: name.to_owned(),
        }
    }

    async fn run(
        now: DateTime<Utc>,
        active: Arc<Mutex<HashMap<AlarmId, ScheduledAlarm>>>,
        snoozes: Arc<Mutex<HashMap<AlarmId, PendingSnooze>>>,
    ) -> Option<NextAlarm> {
        let (tx, rx) = tokio::sync::watch::channel::<Option<NextAlarm>>(None);
        let _ =
            recompute_and_broadcast_next_alarm(chrono_tz::UTC, now, &active, &snoozes, &tx).await;
        rx.borrow().clone()
    }

    #[tokio::test]
    async fn no_alarms_and_no_snoozes_broadcasts_none() {
        let active: Arc<Mutex<HashMap<AlarmId, ScheduledAlarm>>> = Arc::default();
        let snoozes: Arc<Mutex<HashMap<AlarmId, PendingSnooze>>> = Arc::default();
        assert_eq!(run(Utc::now(), active, snoozes).await, None);
    }

    #[tokio::test]
    async fn no_alarms_with_snooze_broadcasts_snooze() {
        let active: Arc<Mutex<HashMap<AlarmId, ScheduledAlarm>>> = Arc::default();
        let snoozes: Arc<Mutex<HashMap<AlarmId, PendingSnooze>>> = Arc::default();
        snoozes
            .lock()
            .await
            .insert(AlarmId::generate(), pending_snooze(42, "snooze"));
        assert_eq!(
            run(Utc::now(), active, snoozes).await,
            Some(NextAlarm {
                fire_at_utc_ms: 42,
                name: "snooze".to_owned(),
            }),
        );
    }

    #[tokio::test]
    async fn scheduled_alarm_resolves_to_its_next_ring() {
        let now = Utc::now();
        let active = Arc::new(Mutex::new(HashMap::from([(
            AlarmId::generate(),
            scheduled("morning"),
        )])));
        assert_eq!(
            run(now, active, Arc::default()).await,
            Some(NextAlarm {
                fire_at_utc_ms: noon_after(now).timestamp_millis(),
                name: "morning".to_owned(),
            }),
        );
    }

    #[tokio::test]
    async fn the_alarm_wins_when_it_rings_before_a_snooze() {
        let now = Utc::now();
        let active = Arc::new(Mutex::new(HashMap::from([(
            AlarmId::generate(),
            scheduled("morning"),
        )])));
        let later = noon_after(now).timestamp_millis() + 1_000_000;
        let snoozes = Arc::new(Mutex::new(HashMap::from([(
            AlarmId::generate(),
            pending_snooze(later, "late snooze"),
        )])));
        assert_eq!(
            run(now, active, snoozes).await,
            Some(NextAlarm {
                fire_at_utc_ms: noon_after(now).timestamp_millis(),
                name: "morning".to_owned(),
            }),
        );
    }

    #[tokio::test]
    async fn a_snooze_wins_when_it_rings_before_the_alarm() {
        let now = Utc::now();
        let active = Arc::new(Mutex::new(HashMap::from([(
            AlarmId::generate(),
            scheduled("morning"),
        )])));
        let earlier = noon_after(now).timestamp_millis() - 1_000_000;
        let snoozes = Arc::new(Mutex::new(HashMap::from([(
            AlarmId::generate(),
            pending_snooze(earlier, "early snooze"),
        )])));
        assert_eq!(
            run(now, active, snoozes).await,
            Some(NextAlarm {
                fire_at_utc_ms: earlier,
                name: "early snooze".to_owned(),
            }),
        );
    }

    /// The list promises the ring the alarm's job will really fire at.
    #[tokio::test]
    async fn a_ring_is_the_tick_the_scheduler_gives_the_same_schedule() {
        let temp_dir = TempDir::new().expect("BUG: failed to create tempdir");
        let (_tz_tx, tz_rx) = tokio::sync::watch::channel(Timezone::default());
        let scheduler = JobScheduler::init(tz_rx, Some(temp_dir.path().join("crontab"))).await;
        let task: bmc_scheduler::BoxedTask = Box::new(|| Box::pin(async {}));
        let job_id = scheduler
            .schedule(
                Schedule::Cron(Cron::from_str(NOON).expect("BUG: failed to parse cron")),
                Task::Async(task),
                JobConfig::new(AlarmScheduler::SCHEDULER_SOURCE),
            )
            .await
            .expect("BUG: failed to schedule cron job");
        let tick = scheduler
            .jobs_by_source(AlarmScheduler::SCHEDULER_SOURCE)
            .await
            .expect("BUG: failed to fetch jobs by source")
            .into_iter()
            .find(|job| job.job_id == job_id)
            .and_then(|job| job.next_tick)
            .expect("BUG: scheduler left next_tick unset on the freshly scheduled job");

        assert_eq!(noon_after(Utc::now()), tick);
    }

    async fn rings(
        now: DateTime<Utc>,
        active: &Mutex<HashMap<AlarmId, ScheduledAlarm>>,
        snoozes: &Mutex<HashMap<AlarmId, PendingSnooze>>,
    ) -> HashMap<AlarmId, UpcomingRing> {
        next_rings(chrono_tz::UTC, now, active, snoozes).await
    }

    #[tokio::test]
    async fn each_alarm_rings_at_its_own_time() {
        let now = Utc::now();
        let alarm_id = AlarmId::generate();
        let active = Mutex::new(HashMap::from([(alarm_id.clone(), scheduled("morning"))]));

        let rings = rings(now, &active, &Mutex::default()).await;

        assert_eq!(
            rings,
            HashMap::from([(
                alarm_id,
                UpcomingRing {
                    at: noon_after(now),
                    kind: RingKind::Scheduled
                }
            )])
        );
    }

    #[tokio::test]
    async fn a_ring_is_worked_out_in_the_zone_given() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).expect("BUG: a valid test instant");
        let alarm_id = AlarmId::generate();
        let active = Mutex::new(HashMap::from([(alarm_id.clone(), scheduled("morning"))]));
        let tokyo = chrono_tz::Asia::Tokyo;

        let rings = next_rings(tokyo, now, &active, &Mutex::default()).await;

        let expected = noon_daily()
            .next_ring(&now.with_timezone(&tokyo))
            .expect("BUG: a daily alarm always rings again");
        assert_eq!(rings[&alarm_id].at, expected);
        assert_ne!(expected, noon_after(now), "Tokyo's noon is not UTC's");
    }

    #[tokio::test]
    async fn a_snooze_before_the_ring_is_the_alarms_next_ring() {
        let now = Utc::now();
        let alarm_id = AlarmId::generate();
        let active = Mutex::new(HashMap::from([(alarm_id.clone(), scheduled("morning"))]));
        let earlier = noon_after(now) - chrono::Duration::minutes(30);
        let snoozes = Mutex::new(HashMap::from([(
            alarm_id.clone(),
            pending_snooze(earlier.timestamp_millis(), "morning"),
        )]));

        let rings = rings(now, &active, &snoozes).await;

        assert_eq!(
            rings,
            HashMap::from([(
                alarm_id,
                UpcomingRing {
                    at: earlier,
                    kind: RingKind::Snoozed
                }
            )])
        );
    }

    #[tokio::test]
    async fn a_snooze_after_the_ring_leaves_the_ring_unsnoozed() {
        let now = Utc::now();
        let alarm_id = AlarmId::generate();
        let active = Mutex::new(HashMap::from([(alarm_id.clone(), scheduled("morning"))]));
        let later = noon_after(now) + chrono::Duration::minutes(30);
        let snoozes = Mutex::new(HashMap::from([(
            alarm_id.clone(),
            pending_snooze(later.timestamp_millis(), "morning"),
        )]));

        let rings = rings(now, &active, &snoozes).await;

        assert_eq!(
            rings,
            HashMap::from([(
                alarm_id,
                UpcomingRing {
                    at: noon_after(now),
                    kind: RingKind::Scheduled
                }
            )])
        );
    }

    #[tokio::test]
    async fn a_snooze_gone_since_the_rings_were_taken_gives_way_to_the_next_ring() {
        let (fired, later) = (AlarmId::generate(), AlarmId::generate());
        let tick = Utc::now() + chrono::Duration::hours(1);
        let rings = HashMap::from([
            (
                fired,
                UpcomingRing {
                    at: tick - chrono::Duration::minutes(30),
                    kind: RingKind::Snoozed,
                },
            ),
            (
                later.clone(),
                UpcomingRing {
                    at: tick,
                    kind: RingKind::Scheduled,
                },
            ),
        ]);
        let active = Mutex::new(HashMap::from([(later, scheduled("morning"))]));

        let next = soonest_ring(&rings, &active, &Mutex::default()).await;

        assert_eq!(
            next,
            Some(NextAlarm {
                fire_at_utc_ms: tick.timestamp_millis(),
                name: "morning".to_owned(),
            })
        );
    }

    /// A map hands its rings out in no order:
    /// with twenty of them, whichever comes first is rarely the soonest.
    #[tokio::test]
    async fn the_soonest_of_many_snoozes_is_next() {
        let mut rings = HashMap::new();
        let mut snoozes = HashMap::new();
        for minutes in 1..=20 {
            let at = DateTime::from_timestamp(1_800_000_000 + minutes * 60, 0)
                .expect("BUG: a valid test instant");
            let id = AlarmId::generate();
            rings.insert(
                id.clone(),
                UpcomingRing {
                    at,
                    kind: RingKind::Snoozed,
                },
            );
            snoozes.insert(
                id,
                pending_snooze(at.timestamp_millis(), &format!("in {minutes}m")),
            );
        }

        let next = soonest_ring(&rings, &Mutex::default(), &Mutex::new(snoozes)).await;

        assert_eq!(next.map(|next| next.name).as_deref(), Some("in 1m"));
    }

    /// Each map hands out a tie in its own order,
    /// so twenty of them catch a sort that leaves ties to the map.
    #[tokio::test]
    async fn alarms_ringing_together_name_the_same_one_every_time() {
        let at = DateTime::from_timestamp(1_800_000_000, 0).expect("BUG: a valid test instant");
        let ring = UpcomingRing {
            at,
            kind: RingKind::Scheduled,
        };
        let (gym, work) = (
            AlarmId::from_str("gym").expect("BUG: a valid test id"),
            AlarmId::from_str("work").expect("BUG: a valid test id"),
        );
        let active = Mutex::new(HashMap::from([
            (gym.clone(), scheduled("Gym")),
            (work.clone(), scheduled("Work")),
        ]));

        let mut named = Vec::new();
        for _ in 0..20 {
            let rings = HashMap::from([(gym.clone(), ring), (work.clone(), ring)]);
            let next = soonest_ring(&rings, &active, &Mutex::default()).await;
            named.push(next.map(|next| next.name));
        }

        assert!(
            named.iter().all(|name| name.as_deref() == Some("Gym")),
            "{named:?}"
        );
    }
}
