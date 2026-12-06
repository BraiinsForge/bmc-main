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
            snoozed: false,
        },
    )]);

    let list = alarm_list(vec![alarm], &rings, chrono_tz::Europe::Prague);

    assert_eq!(
        list[0].next_ring,
        Some(NextRing {
            at: utc("2026-12-07T23:30:00Z"),
            local_weekday: WeekDay::Tuesday,
            snoozed: false,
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
            snoozed: false,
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
            snoozed: true,
        },
    )]);

    let list = alarm_list(vec![alarm], &rings, chrono_tz::Europe::Prague);

    assert!(list[0].next_ring.is_some_and(|ring| ring.snoozed));
}
