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

//! The alarm screens' side of the tray: the list and the editor over it,
//! the requests they send bmc, each under a serial of its own, and the answers routed back.

mod draft_ring;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bmc_system_overlay::{
    AlarmManagementRequest, AlarmOutcome, AlarmResult, ListedAlarm, TouchInput,
};

use self::draft_ring::DraftRing;
use crate::alarm_editor::{Action, AlarmEditor};
use crate::alarm_list::{AlarmList, AlarmListAction};
use crate::ui::settings::alarms::editor::EditorView;
use crate::ui::settings::alarms::{AlarmListView, Failure};

/// An alarm or scene change is a config write and a list; one unanswered this long is taken as failed,
/// as is a restart request (`fsm::RESTART_TIMEOUT`).
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How long past its timeout a request still takes a late answer,
/// so an edit that did go through closes its editor.
const LATE_ANSWER_KEPT: Duration = Duration::from_secs(60);

/// What a request out to bmc was for, so its answer reaches what asked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Switch {
        id: String,
    },
    /// `None` for an alarm being added, whose id the answer brings.
    Save {
        id: Option<String>,
    },
    Delete,
    /// Taking back an alarm that was added after the user was told it was not.
    TakeBack,
}

#[derive(Debug)]
pub(crate) struct Alarms {
    list: AlarmList,
    editor: Option<AlarmEditor>,
    draft_ring: DraftRing,
    /// The serial the next request goes out under.
    next_serial: u32,
    /// Each request out, by serial.
    asked: Vec<Out>,
}

/// A request out to bmc.
#[derive(Debug)]
struct Out {
    serial: u32,
    asked: Asked,
    since: Instant,
    awaiting: Awaiting,
}

/// What a request out still waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Awaiting {
    Answer,
    /// It went unanswered past its timeout and was taken as failed.
    LateAnswer,
    /// The user was told this add failed, so the alarm must not ring:
    /// it is taken back if bmc adds it after all, however late.
    LateAdd,
}

impl Alarms {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            list: AlarmList::new(now),
            editor: None,
            draft_ring: DraftRing::default(),
            next_serial: 1,
            asked: Vec::new(),
        }
    }

    /// Whether a press on `key` ripples on the alarm screens.
    pub(crate) fn ripples(key: &str) -> bool {
        AlarmList::ripples(key) || crate::ui::settings::alarms::editor::ripples(key)
    }

    /// The touches resolved for the next frame, on the Alarms page:
    /// the editor takes them while it is open, the list otherwise.
    pub(crate) fn on_touches(
        &mut self,
        touches: &TouchInput,
        alarms: &[ListedAlarm],
        now: Instant,
    ) -> Option<AlarmManagementRequest> {
        if let Some(editor) = self.editor.as_mut() {
            return match editor.on_touches(touches, now) {
                Some(action) => self.editor_action(action, now),
                None => None,
            };
        }
        let (key, _) = touches.click.as_ref()?;
        match self.list.tap(key, alarms) {
            Some(AlarmListAction::OpenEditor(id)) => {
                if let Some(alarm) = alarms.iter().find(|alarm| alarm.id == id) {
                    self.open(AlarmEditor::edit(alarm));
                }
                None
            }
            Some(AlarmListAction::AddAlarm) => {
                self.open(AlarmEditor::new_alarm());
                None
            }
            Some(AlarmListAction::Toggle { id, enabled }) => {
                let serial = self.ask(Asked::Switch { id: id.clone() }, now);
                Some(AlarmManagementRequest::SetEnabled {
                    serial,
                    id,
                    enabled,
                })
            }
            None => None,
        }
    }

    fn open(&mut self, editor: AlarmEditor) {
        self.editor = Some(editor);
        self.draft_ring = DraftRing::default();
    }

    fn editor_action(&mut self, action: Action, now: Instant) -> Option<AlarmManagementRequest> {
        match action {
            Action::Save {
                id,
                hour,
                minute,
                days,
            } => {
                let serial = self.ask(Asked::Save { id: id.clone() }, now);
                if let Some(editor) = self.editor.as_mut() {
                    editor.saving(serial, now);
                }
                Some(match id {
                    Some(id) => AlarmManagementRequest::Edit {
                        serial,
                        id,
                        hour,
                        minute,
                        days,
                    },
                    None => AlarmManagementRequest::Add {
                        serial,
                        hour,
                        minute,
                        days,
                    },
                })
            }
            Action::Delete(id) => {
                let serial = self.ask(Asked::Delete, now);
                if let Some(editor) = self.editor.as_mut() {
                    editor.deleting(serial, now);
                }
                Some(AlarmManagementRequest::Remove { serial, id })
            }
            Action::Close => {
                self.editor = None;
                None
            }
        }
    }

    fn ask(&mut self, asked: Asked, now: Instant) -> u32 {
        let serial = self.take_serial();
        self.asked.push(Out {
            serial,
            asked,
            since: now,
            awaiting: Awaiting::Answer,
        });
        serial
    }

    fn take_serial(&mut self) -> u32 {
        let serial = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1).max(1);
        serial
    }

    /// The question when the open editor's draft would ring, unless bmc has said or is being asked.
    pub(crate) fn ask_draft_ring(
        &mut self,
        now: Instant,
        wall: SystemTime,
    ) -> Option<AlarmManagementRequest> {
        let draft = self.editor.as_ref()?.draft_without_ring(wall)?;
        if !self.draft_ring.unknown(draft, now, wall) {
            return None;
        }
        let serial = self.take_serial();
        self.draft_ring.asked(serial, draft, now);
        Some(AlarmManagementRequest::QueryDraftRing {
            serial,
            hour: draft.hour,
            minute: draft.minute,
            days: draft.days,
        })
    }

    pub(crate) fn on_draft_ring(&mut self, answer: bmc_system_overlay::DraftRing) {
        self.draft_ring.on_answer(answer.serial, answer.ring);
    }

    /// When the open editor's draft would ring, as far as bmc has said.
    pub(crate) fn draft_ring(&self, now: Instant) -> Option<SystemTime> {
        self.draft_ring.shown(now)
    }

    /// The device moved to another time zone, where the open editor's draft rings at another instant.
    pub(crate) fn on_time_zone(&mut self) {
        self.draft_ring.ask_again();
    }

    /// A complete list from bmc.
    pub(crate) fn on_list(&mut self, alarms: &[ListedAlarm]) {
        self.list.on_list(alarms);
        if let Some(Action::Close) = self
            .editor
            .as_mut()
            .and_then(|editor| editor.on_alarms(alarms))
        {
            self.editor = None;
        }
    }

    /// bmc's answer to one of our requests, with `alarms` the list bmc sent ahead of it;
    /// an answer to a request this tray did not send is ignored.
    /// Returns the request that takes back an alarm added after the user was told it was not.
    pub(crate) fn on_result(
        &mut self,
        result: &AlarmResult,
        alarms: &[ListedAlarm],
        now: Instant,
    ) -> Option<AlarmManagementRequest> {
        let index = self
            .asked
            .iter()
            .position(|out| out.serial == result.serial)?;
        let out = self.asked.remove(index);
        if out.awaiting == Awaiting::LateAdd {
            let id = result
                .id
                .clone()
                .filter(|_| result.outcome == AlarmOutcome::Ok)?;
            let serial = self.ask(Asked::TakeBack, now);
            return Some(AlarmManagementRequest::Remove { serial, id });
        }
        // A late answer to a switch settles nothing: the list bmc sent since says where it stands.
        if out.awaiting == Awaiting::LateAnswer && matches!(out.asked, Asked::Switch { .. }) {
            return None;
        }
        // With the editor that sent it gone, the list stays on the page the user left it on.
        let editor_waits = self.editor_awaits(out.serial);
        let saved = self.answered(
            out.serial,
            out.asked,
            failure_of(result.outcome),
            result.id.as_deref(),
            now,
        );
        if let Some(saved) = saved.filter(|_| editor_waits) {
            self.list.show_alarm(&saved, alarms);
        }
        None
    }

    fn editor_awaits(&self, serial: u32) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.awaits(serial))
    }

    /// Hands the answer, `None` when done, to what asked, returning the alarm a save made or changed.
    fn answered(
        &mut self,
        serial: u32,
        asked: Asked,
        failure: Option<Failure>,
        id: Option<&str>,
        now: Instant,
    ) -> Option<String> {
        match asked {
            Asked::Switch { id } => {
                // One past its timeout waits only for a late answer: it is no newer turn.
                let turned_again = self.asked.iter().any(|newer| {
                    newer.serial != serial
                        && newer.awaiting == Awaiting::Answer
                        && matches!(&newer.asked, Asked::Switch { id: newer } if *newer == id)
                });
                if !turned_again {
                    self.list.on_toggle_answer(&id, failure, now);
                }
                None
            }
            Asked::Save { id: asked_for } => {
                self.editor_answered(serial, failure);
                failure
                    .is_none()
                    .then(|| id.map(str::to_owned).or(asked_for))
                    .flatten()
            }
            Asked::Delete => {
                self.editor_answered(serial, failure);
                None
            }
            Asked::TakeBack => {
                match failure {
                    Some(Failure::TooLong) => tracing::warn!(
                        "no answer yet to taking back an alarm reported as not added"
                    ),
                    Some(failure) => tracing::warn!(
                        ?failure,
                        "could not take back an alarm reported as not added"
                    ),
                    None => tracing::info!("took back an alarm reported as not added"),
                }
                None
            }
        }
    }

    fn editor_answered(&mut self, serial: u32, failure: Option<Failure>) {
        if let Some(Action::Close) = self
            .editor
            .as_mut()
            .and_then(|editor| editor.on_result(serial, failure))
        {
            self.editor = None;
        }
    }

    /// Drop an open editor and its draft when the tray goes away or starts over.
    pub(crate) fn close_editor(&mut self) {
        self.editor = None;
    }

    /// A new visit: the editor's draft is dropped and the list starts on its first page,
    /// as Settings starts on its first category.
    pub(crate) fn start_over(&mut self) {
        self.close_editor();
        self.list.show_first_page();
    }

    /// Moves on to `now`: a request bmc has not answered in time fails,
    /// and one past its timeout long enough stops waiting for a late answer.
    pub(crate) fn tick(&mut self, now: Instant) {
        self.list.tick(now);
        self.asked.retain(|out| {
            out.awaiting != Awaiting::LateAnswer
                || now < out.since + REQUEST_TIMEOUT + LATE_ANSWER_KEPT
        });
        let mut due = Vec::new();
        for out in &mut self.asked {
            if out.awaiting == Awaiting::Answer && now >= out.since + REQUEST_TIMEOUT {
                let told = self
                    .editor
                    .as_ref()
                    .is_some_and(|editor| editor.awaits(out.serial));
                out.awaiting = if told && out.asked == (Asked::Save { id: None }) {
                    Awaiting::LateAdd
                } else {
                    Awaiting::LateAnswer
                };
                tracing::warn!(
                    serial = out.serial,
                    asked = ?out.asked,
                    "no answer to an alarm request; taking it as failed"
                );
                due.push((out.serial, out.asked.clone()));
            }
        }
        for (serial, asked) in due {
            let _ = self.answered(serial, asked, Some(Failure::TooLong), None, now);
        }
    }

    pub(crate) fn list_view(&self, now: Instant) -> AlarmListView {
        self.list.view(now)
    }

    pub(crate) fn editor_view(&self, now: Instant) -> Option<EditorView> {
        self.editor.as_ref().map(|editor| editor.view(now))
    }

    /// When what the tray shows of alarms next changes with no touch or answer: the minute's turn,
    /// which moves every "in …" countdown, the summaries' included, a request's deadline,
    /// which a switch on the main page's summary waits on too, and while `on_page`,
    /// the list's and the editor's timers.
    pub(crate) fn next_change(
        &self,
        now: Instant,
        wall: SystemTime,
        on_page: bool,
    ) -> Option<Instant> {
        let minute = Some(now + until_next_minute(wall));
        let deadline = self
            .asked
            .iter()
            .filter(|out| out.awaiting == Awaiting::Answer)
            .map(|out| out.since + REQUEST_TIMEOUT)
            .min();
        if !on_page {
            return [deadline, minute].into_iter().flatten().min();
        }
        [
            self.list.next_wake(now),
            self.editor
                .as_ref()
                .and_then(|editor| editor.next_frame(now)),
            self.draft_ring.next_change(now),
            deadline,
            minute,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Whether the editor needs the next frame at once: a wheel settling, or a timer that is due.
    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.editor
            .as_ref()
            .and_then(|editor| editor.next_frame(now))
            .is_some_and(|at| at <= now)
    }
}

/// Why bmc refused a request, `None` when it is done.
/// Not found counts as done: the alarm went while the request was out,
/// and the list bmc sent ahead no longer shows it.
fn failure_of(outcome: AlarmOutcome) -> Option<Failure> {
    match outcome {
        AlarmOutcome::Ok | AlarmOutcome::NotFound => None,
        AlarmOutcome::NotSaved => Some(Failure::NotSaved),
        AlarmOutcome::NotScheduled => Some(Failure::NotScheduled),
        AlarmOutcome::Failed => Some(Failure::Other),
        // The wire enum is non-exhaustive: a cause a newer protocol adds still failed.
        _ => {
            tracing::warn!(
                ?outcome,
                "an alarm request failed for a cause the tray does not know"
            );
            Some(Failure::Other)
        }
    }
}

/// How long until `wall`'s next whole minute.
fn until_next_minute(wall: SystemTime) -> Duration {
    let since_epoch = wall.duration_since(UNIX_EPOCH).unwrap_or_default();
    let into_minute = Duration::new(since_epoch.as_secs() % 60, since_epoch.subsec_nanos());
    Duration::from_mins(1).saturating_sub(into_minute)
}

#[cfg(test)]
mod tests;
