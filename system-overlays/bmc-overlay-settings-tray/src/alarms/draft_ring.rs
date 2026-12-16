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

//! When the editor's draft would ring. bmc has the time zone and the rule alarms ring by,
//! so the tray asks, and asks again as the draft changes.

use std::time::{Instant, SystemTime};

use super::REQUEST_TIMEOUT;
use crate::PENDING_SHOWS_AFTER;
use crate::alarm_editor::Draft;

#[derive(Debug, Default)]
pub(super) struct DraftRing {
    /// The question out. One at a time, so a rolling wheel asks no faster than bmc answers.
    out: Option<Question>,
    answer: Option<Answer>,
}

#[derive(Debug)]
struct Question {
    serial: u32,
    /// The draft asked about, `None` once the time zone changed since,
    /// as the answer on its way may still be in the old one.
    draft: Option<Draft>,
    since: Instant,
}

#[derive(Debug)]
struct Answer {
    /// The draft it holds for, `None` once the time zone changed since.
    draft: Option<Draft>,
    ring: Option<SystemTime>,
}

impl DraftRing {
    /// Whether bmc has to be asked about `draft`:
    /// what it said is for another one, or that ring is over.
    pub(super) fn unknown(&self, draft: Draft, now: Instant, wall: SystemTime) -> bool {
        if let Some(question) = &self.out {
            return now >= question.since + REQUEST_TIMEOUT;
        }
        !self.answer.as_ref().is_some_and(|answer| {
            answer.draft == Some(draft) && answer.ring.is_none_or(|ring| ring > wall)
        })
    }

    pub(super) fn asked(&mut self, serial: u32, draft: Draft, now: Instant) {
        if let Some(unanswered) = self.out.replace(Question {
            serial,
            draft: Some(draft),
            since: now,
        }) {
            tracing::warn!(
                serial = unanswered.serial,
                "no answer to when a draft would ring; asking again"
            );
        }
    }

    pub(super) fn on_answer(&mut self, serial: u32, ring: Option<SystemTime>) {
        if let Some(question) = self.out.take_if(|question| question.serial == serial) {
            self.answer = Some(Answer {
                draft: question.draft,
                ring,
            });
        }
    }

    /// Asks anew about the same draft, the last answer showing meanwhile.
    pub(super) fn ask_again(&mut self) {
        if let Some(question) = self.out.as_mut() {
            question.draft = None;
        }
        if let Some(answer) = self.answer.as_mut() {
            answer.draft = None;
        }
    }

    /// The ring to show: the last answer while the next one is due any moment,
    /// so a rolling wheel does not blink it, and none once the wait is long enough to notice.
    pub(super) fn shown(&self, now: Instant) -> Option<SystemTime> {
        if self
            .out
            .as_ref()
            .is_some_and(|question| now >= question.since + PENDING_SHOWS_AFTER)
        {
            return None;
        }
        self.answer.as_ref()?.ring
    }

    /// When this next changes with no answer: the shown ring goes, then the question is asked again.
    pub(super) fn next_change(&self, now: Instant) -> Option<Instant> {
        let since = self.out.as_ref()?.since;
        [since + PENDING_SHOWS_AFTER, since + REQUEST_TIMEOUT]
            .into_iter()
            .find(|&at| at > now)
    }
}
