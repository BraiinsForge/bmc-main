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

//! What the alarm list remembers between frames: the page shown,
//! the switches bmc has not settled, the switches it refused, and how late the list is.
//!
//! It answers taps with what to do and leaves the requests to its caller.

use std::time::{Duration, Instant};

use bmc_system_overlay::ListedAlarm;

use crate::ui::settings::alarms::{AlarmListView, Failure, PendingSwitch, RefusedSwitch, shows_on};

pub const PAGE_SIZE: usize = 4;
/// So a list that arrives at once never flashes skeleton rows.
const SKELETON_AFTER: Duration = Duration::from_millis(300);
/// bmc replays the list on bind, so one this late means something is broken.
const LATE_AFTER: Duration = Duration::from_secs(5);
const REFUSAL_SHOWS_FOR: Duration = Duration::from_secs(3);

/// The header's "Add alarm" and the empty list's button: the two never show together.
pub const ADD_KEY: &str = "alarms_add";
pub const PAGE_UP_KEY: &str = "alarms_page_up";
pub const PAGE_DOWN_KEY: &str = "alarms_page_down";
const ROW_KEY_PREFIX: &str = "alarm_row:";
const SWITCH_KEY_PREFIX: &str = "alarm_switch:";

/// The touch key of the row that opens alarm `id` in the editor.
#[must_use]
pub fn row_key(id: &str) -> String {
    format!("{ROW_KEY_PREFIX}{id}")
}

/// The touch key of alarm `id`'s switch.
#[must_use]
pub fn switch_key(id: &str) -> String {
    format!("{SWITCH_KEY_PREFIX}{id}")
}

/// The alarms in the order the list shows them: by time of day.
#[must_use]
pub fn in_order(alarms: &[ListedAlarm]) -> Vec<&ListedAlarm> {
    let mut ordered: Vec<&ListedAlarm> = alarms.iter().collect();
    ordered.sort_by(|a, b| (a.hour, a.minute, &a.id).cmp(&(b.hour, b.minute, &b.id)));
    ordered
}

/// The pages `alarms` alarms take; an empty list still shows one.
#[must_use]
pub fn page_count(alarms: usize) -> usize {
    alarms.div_ceil(PAGE_SIZE).max(1)
}

/// What a tap on the list asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlarmListAction {
    OpenEditor(String),
    AddAlarm,
    /// Ask bmc to turn the alarm on or off; the switch already shows `enabled`.
    Toggle {
        id: String,
        enabled: bool,
    },
}

/// The wait for bmc's first list.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wait {
    since: Instant,
    late: LateNotice,
}

/// Whether the log has heard that the list is late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LateNotice {
    Pending,
    Logged,
}

/// A refused switch, while its row says so.
#[derive(Debug, Clone, PartialEq)]
struct ShownRefusal {
    switch: RefusedSwitch,
    until: Instant,
}

/// The list's own state; the alarms themselves are the caller's, handed in where they count.
#[derive(Debug, Clone, PartialEq)]
pub struct AlarmList {
    /// Until the first list arrives.
    wait: Option<Wait>,
    page: usize,
    switching: Vec<PendingSwitch>,
    refused: Vec<ShownRefusal>,
}

impl AlarmList {
    /// A list that has been waiting for bmc's list since `now`.
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            wait: Some(Wait {
                since: now,
                late: LateNotice::Pending,
            }),
            page: 0,
            switching: Vec::new(),
            refused: Vec::new(),
        }
    }

    /// Whether a press on `key` ripples: one on the list's own controls but its switches,
    /// which have no ripple to draw.
    #[must_use]
    pub fn ripples(key: &str) -> bool {
        matches!(key, ADD_KEY | PAGE_UP_KEY | PAGE_DOWN_KEY) || key.starts_with(ROW_KEY_PREFIX)
    }

    /// A complete list from bmc. A switch turned here keeps the state it was turned to
    /// until bmc answers, as a list sent for an earlier turn can still be on its way;
    /// a page the list no longer fills gives way to the last one it does.
    pub fn on_list(&mut self, alarms: &[ListedAlarm]) {
        self.wait = None;
        self.switching
            .retain(|switch| alarms.iter().any(|alarm| alarm.id == switch.id));
        self.page = self.page.min(page_count(alarms.len()) - 1);
    }

    pub fn show_first_page(&mut self) {
        self.page = 0;
    }

    /// Turn to the page of `alarms` that shows alarm `id`, as after it was saved.
    pub fn show_alarm(&mut self, id: &str, alarms: &[ListedAlarm]) {
        if let Some(index) = in_order(alarms).iter().position(|alarm| alarm.id == id) {
            self.page = index.div_euclid(PAGE_SIZE);
        }
    }

    /// bmc's answer to the latest turn of alarm `id`'s switch, `None` when it was done:
    /// the list it sent first shows the alarm as it is now.
    /// A refusal flips the switch back and says why in its row for a while.
    pub fn on_toggle_answer(&mut self, id: &str, failure: Option<Failure>, now: Instant) {
        let Some(index) = self.switching.iter().position(|switch| switch.id == id) else {
            return;
        };
        let PendingSwitch { id, enabled } = self.switching.remove(index);
        if let Some(failure) = failure {
            self.refused.push(ShownRefusal {
                switch: RefusedSwitch {
                    id,
                    enabled,
                    failure,
                },
                until: now + REFUSAL_SHOWS_FOR,
            });
        }
    }

    /// What a tap on `key` asks for, with `alarms` the list as bmc last sent it;
    /// `None` for a tap handled here, such as a page turn, one on nothing, and any until a first list arrived.
    pub fn tap(&mut self, key: &str, alarms: &[ListedAlarm]) -> Option<AlarmListAction> {
        if self.wait.is_some() {
            return None;
        }
        match key {
            ADD_KEY => Some(AlarmListAction::AddAlarm),
            PAGE_UP_KEY if self.page > 0 => {
                self.page -= 1;
                None
            }
            PAGE_DOWN_KEY if self.page + 1 < page_count(alarms.len()) => {
                self.page += 1;
                None
            }
            key => {
                if let Some(id) = key.strip_prefix(ROW_KEY_PREFIX) {
                    let listed = alarms.iter().any(|alarm| alarm.id == id);
                    return listed.then(|| AlarmListAction::OpenEditor(id.to_owned()));
                }
                let id = key.strip_prefix(SWITCH_KEY_PREFIX)?;
                let alarm = alarms.iter().find(|alarm| alarm.id == id)?;
                let enabled = !shows_on(&self.switching, alarm);
                self.switching.retain(|switch| switch.id != id);
                self.switching.push(PendingSwitch {
                    id: id.to_owned(),
                    enabled,
                });
                self.refused.retain(|refusal| refusal.switch.id != id);
                Some(AlarmListAction::Toggle {
                    id: id.to_owned(),
                    enabled,
                })
            }
        }
    }

    /// Moves on to `now`: drops the refusals whose time is up, and warns once of a list that is late.
    pub fn tick(&mut self, now: Instant) {
        self.refused.retain(|refusal| now < refusal.until);
        if let Some(wait) = self.wait.as_mut()
            && wait.late == LateNotice::Pending
            && now >= wait.since + LATE_AFTER
        {
            wait.late = LateNotice::Logged;
            tracing::warn!(
                waited = ?LATE_AFTER,
                "no alarm list from the compositor; the alarm page shows skeleton rows"
            );
        }
    }

    /// When what the list shows or reports next changes with time alone.
    #[must_use]
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let skeleton = self.wait.map(|wait| wait.since + SKELETON_AFTER);
        let late = self
            .wait
            .filter(|wait| wait.late == LateNotice::Pending)
            .map(|wait| wait.since + LATE_AFTER);
        let refusal_ends = self.refused.iter().map(|refusal| refusal.until).min();
        [skeleton, late, refusal_ends]
            .into_iter()
            .flatten()
            .filter(|&at| at > now)
            .min()
    }

    #[must_use]
    pub fn view(&self, now: Instant) -> AlarmListView {
        AlarmListView {
            page: self.page,
            switching: self.switching.clone(),
            refused: self
                .refused
                .iter()
                .filter(|refusal| now < refusal.until)
                .map(|refusal| refusal.switch.clone())
                .collect(),
            skeleton: self
                .wait
                .is_some_and(|wait| now >= wait.since + SKELETON_AFTER),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use bmc_system_overlay::{Days, ListedAlarm};

    use super::{
        AlarmList, AlarmListAction, PAGE_DOWN_KEY, PAGE_UP_KEY, REFUSAL_SHOWS_FOR, SKELETON_AFTER,
        row_key, switch_key,
    };
    use crate::ui::settings::alarms::{Failure, RefusedSwitch};

    fn alarm(id: &str, hour: u32, enabled: bool) -> ListedAlarm {
        ListedAlarm {
            id: id.to_owned(),
            hour,
            minute: 0,
            days: Days::empty(),
            enabled,
            next_ring: None,
        }
    }

    /// `count` alarms an hour apart, `a0` the earliest.
    fn alarms(count: u32) -> Vec<ListedAlarm> {
        (0..count)
            .map(|index| alarm(&format!("a{index}"), index, true))
            .collect()
    }

    /// A list with the alarms bmc last sent it, handed to each call that takes them.
    struct Listed {
        list: AlarmList,
        alarms: Vec<ListedAlarm>,
    }

    impl Listed {
        fn tap(&mut self, key: &str) -> Option<AlarmListAction> {
            self.list.tap(key, &self.alarms)
        }

        fn show_alarm(&mut self, id: &str) {
            self.list.show_alarm(id, &self.alarms);
        }

        fn on_list(&mut self, alarms: &[ListedAlarm]) {
            self.alarms = alarms.to_vec();
            self.list.on_list(alarms);
        }
    }

    impl std::ops::Deref for Listed {
        type Target = AlarmList;

        fn deref(&self) -> &AlarmList {
            &self.list
        }
    }

    impl std::ops::DerefMut for Listed {
        fn deref_mut(&mut self) -> &mut AlarmList {
            &mut self.list
        }
    }

    fn listed(alarms: &[ListedAlarm], t0: Instant) -> Listed {
        let mut list = Listed {
            list: AlarmList::new(t0),
            alarms: Vec::new(),
        };
        list.on_list(alarms);
        list
    }

    fn shown_on(list: &Listed, id: &str) -> bool {
        let alarm = list
            .alarms
            .iter()
            .find(|alarm| alarm.id == id)
            .expect("BUG: the test lists the alarm");
        list.view(Instant::now()).shows_on(alarm)
    }

    #[test]
    fn no_skeleton_shows_before_its_wait_is_up() {
        let t0 = Instant::now();
        let list = AlarmList::new(t0);
        assert!(!list.view(t0 + SKELETON_AFTER / 2).skeleton);
    }

    #[test]
    fn a_late_list_shows_the_skeleton_until_it_arrives() {
        let t0 = Instant::now();
        let mut list = AlarmList::new(t0);
        assert!(list.view(t0 + SKELETON_AFTER).skeleton);
        list.on_list(&alarms(1));
        assert!(!list.view(t0 + SKELETON_AFTER).skeleton);
    }

    #[test]
    fn the_wait_wakes_the_caller_for_the_skeleton() {
        let t0 = Instant::now();
        assert_eq!(AlarmList::new(t0).next_wake(t0), Some(t0 + SKELETON_AFTER));
    }

    #[test]
    fn an_arrived_list_with_nothing_refused_needs_no_wake() {
        let t0 = Instant::now();
        assert_eq!(listed(&alarms(1), t0).next_wake(t0), None);
    }

    #[test]
    fn rows_sort_by_time_of_day() {
        // Listed, and named, against the order of the day.
        let list = vec![alarm("a-nine", 9, true), alarm("b-six", 6, true)];
        let ids: Vec<&str> = super::in_order(&list)
            .iter()
            .map(|alarm| alarm.id.as_str())
            .collect();
        assert_eq!(ids, ["b-six", "a-nine"]);
    }

    #[test]
    fn a_tap_on_a_row_opens_its_alarm() {
        let mut list = listed(&alarms(2), Instant::now());
        assert_eq!(
            list.tap(&row_key("a1")),
            Some(AlarmListAction::OpenEditor("a1".to_owned()))
        );
    }

    #[test]
    fn add_waits_for_the_list() {
        let mut list = AlarmList::new(Instant::now());
        assert_eq!(list.tap(super::ADD_KEY, &[]), None);
        list.on_list(&[]);
        assert_eq!(
            list.tap(super::ADD_KEY, &[]),
            Some(AlarmListAction::AddAlarm)
        );
    }

    #[test]
    fn a_switch_asks_for_the_opposite_state_and_shows_it_at_once() {
        let mut list = listed(&[alarm("a", 7, true)], Instant::now());
        assert_eq!(
            list.tap(&switch_key("a")),
            Some(AlarmListAction::Toggle {
                id: "a".to_owned(),
                enabled: false,
            })
        );
        assert!(!shown_on(&list, "a"));
    }

    #[test]
    fn a_second_tap_before_bmc_answers_turns_the_switch_back() {
        let mut list = listed(&[alarm("a", 7, true)], Instant::now());
        list.tap(&switch_key("a"));
        assert_eq!(
            list.tap(&switch_key("a")),
            Some(AlarmListAction::Toggle {
                id: "a".to_owned(),
                enabled: true,
            })
        );
    }

    #[test]
    fn a_list_bmc_sent_for_an_earlier_turn_keeps_the_switch_turned() {
        let mut list = listed(&[alarm("a", 7, true)], Instant::now());
        list.tap(&switch_key("a"));
        list.tap(&switch_key("a"));
        list.tap(&switch_key("a"));
        list.on_list(&[alarm("a", 7, false)]);
        list.on_list(&[alarm("a", 7, true)]);
        assert!(!shown_on(&list, "a"));
    }

    #[test]
    fn after_the_answer_the_list_decides_alone() {
        let t0 = Instant::now();
        let mut list = listed(&[alarm("a", 7, true)], t0);
        list.tap(&switch_key("a"));
        list.on_list(&[alarm("a", 7, false)]);
        list.on_toggle_answer("a", None, t0);
        list.on_list(&[alarm("a", 7, true)]);
        assert!(shown_on(&list, "a"));
    }

    #[test]
    fn a_list_sent_before_bmc_turned_the_alarm_keeps_the_switch_turned() {
        let mut list = listed(&[alarm("a", 7, true), alarm("b", 8, true)], Instant::now());
        list.tap(&switch_key("a"));
        list.on_list(&[alarm("a", 7, true), alarm("b", 8, false)]);
        assert!(!shown_on(&list, "a"));
    }

    #[test]
    fn a_refused_switch_flips_back_and_says_so_for_a_while() {
        let t0 = Instant::now();
        let mut list = listed(&[alarm("a", 7, true)], t0);
        list.tap(&switch_key("a"));
        list.on_toggle_answer("a", Some(Failure::NotSaved), t0);
        assert!(shown_on(&list, "a"));
        let refused = RefusedSwitch {
            id: "a".to_owned(),
            enabled: false,
            failure: Failure::NotSaved,
        };
        assert_eq!(list.view(t0 + REFUSAL_SHOWS_FOR / 2).refused, [refused]);
        assert_eq!(list.view(t0 + REFUSAL_SHOWS_FOR).refused, []);
    }

    #[test]
    fn two_refused_switches_each_say_why() {
        let t0 = Instant::now();
        let mut list = listed(&[alarm("a", 7, true), alarm("b", 8, true)], t0);
        list.tap(&switch_key("a"));
        list.tap(&switch_key("b"));
        list.on_toggle_answer("a", Some(Failure::NotSaved), t0);
        list.on_toggle_answer("b", Some(Failure::NotScheduled), t0);
        let failures: Vec<_> = list
            .view(t0)
            .refused
            .into_iter()
            .map(|refused| (refused.id, refused.failure))
            .collect();
        assert_eq!(
            failures,
            [
                ("a".to_owned(), Failure::NotSaved),
                ("b".to_owned(), Failure::NotScheduled)
            ]
        );
    }

    #[test]
    fn a_refusal_wakes_the_caller_when_its_message_goes() {
        let t0 = Instant::now();
        let mut list = listed(&[alarm("a", 7, true)], t0);
        list.tap(&switch_key("a"));
        list.on_toggle_answer("a", Some(Failure::NotSaved), t0);
        assert_eq!(list.next_wake(t0), Some(t0 + REFUSAL_SHOWS_FOR));
    }

    #[test]
    fn turning_the_switch_again_clears_its_refusal() {
        let t0 = Instant::now();
        let mut list = listed(&[alarm("a", 7, true)], t0);
        list.tap(&switch_key("a"));
        list.on_toggle_answer("a", Some(Failure::NotSaved), t0);
        list.tap(&switch_key("a"));
        assert_eq!(list.view(t0).refused, []);
    }

    #[test]
    fn an_accepted_switch_waits_no_longer() {
        let t0 = Instant::now();
        let mut list = listed(&[alarm("a", 7, true)], t0);
        list.tap(&switch_key("a"));
        list.on_toggle_answer("a", None, t0);
        assert!(list.view(t0).switching.is_empty());
    }

    #[test]
    fn the_arrows_page_through_the_list_and_stop_at_its_ends() {
        let mut list = listed(&alarms(9), Instant::now());
        assert_eq!(list.tap(PAGE_UP_KEY), None);
        let mut page_after = |key| {
            list.tap(key);
            list.view(Instant::now()).page
        };
        assert_eq!(page_after(PAGE_DOWN_KEY), 1);
        assert_eq!(page_after(PAGE_DOWN_KEY), 2);
        assert_eq!(page_after(PAGE_DOWN_KEY), 2, "no page after the last");
        assert_eq!(page_after(PAGE_UP_KEY), 1);
    }

    #[test]
    fn deleting_a_pages_last_alarm_goes_back_a_page() {
        let mut list = listed(&alarms(5), Instant::now());
        list.tap(PAGE_DOWN_KEY);
        list.on_list(&alarms(4));
        assert_eq!(list.view(Instant::now()).page, 0);
    }

    #[test]
    fn a_saved_alarm_shows_on_its_page() {
        let mut list = listed(&alarms(6), Instant::now());
        list.show_alarm("a5");
        assert_eq!(list.view(Instant::now()).page, 1);
        list.show_alarm("a0");
        assert_eq!(list.view(Instant::now()).page, 0);
    }

    #[test]
    fn the_late_list_is_warned_of_once() {
        let t0 = Instant::now();
        let mut list = AlarmList::new(t0);
        let late = t0 + super::LATE_AFTER;
        assert_eq!(list.next_wake(t0 + SKELETON_AFTER), Some(late));
        list.tick(late);
        assert_eq!(
            list.next_wake(t0 + SKELETON_AFTER),
            None,
            "warned, it wakes no more for the late list"
        );
    }

    #[test]
    fn the_list_ripples_on_its_own_controls_and_no_others() {
        assert!(AlarmList::ripples(&row_key("a")));
        assert!(AlarmList::ripples(PAGE_DOWN_KEY));
        assert!(!AlarmList::ripples("settings_back"));
    }

    #[test]
    fn a_switch_press_starts_no_ripple() {
        assert!(!AlarmList::ripples(&switch_key("a")));
    }

    #[test]
    fn a_tap_on_a_row_gone_from_the_list_opens_nothing() {
        let mut list = listed(&alarms(1), Instant::now());
        list.on_list(&[]);
        assert_eq!(list.tap(&row_key("a0")), None);
    }
}
