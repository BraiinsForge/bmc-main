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

//! A main-page slider's value, and the requests that carry it to bmc.

use std::time::{Duration, Instant};

/// After a ± step tap, incoming events for that setting stay dropped for this
/// settle window (extended per tap) so a late in-flight echo of our own write
/// cannot snap the value back and steal the base of the next tap. External
/// changes landing inside the window are lost until the next broadcast —
/// accepted.
pub(crate) const STEP_ECHO_SETTLE: Duration = Duration::from_millis(300);

/// Least time between two requests from a drag.
/// bmc saves the config file to flash on every one, and a finger resting
/// on a stop boundary would otherwise send one per frame;
/// the value itself still follows the finger every frame.
/// Kept under [`STEP_ECHO_SETTLE`], so the echo of a held-back request
/// still lands inside its window.
pub(crate) const SEND_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SliderValue {
    pub(crate) value: u8,
    /// End of the window in which bmc's echo of our own write is dropped.
    settle_until: Option<Instant>,
    /// A value taken here that bmc has not been asked for yet.
    unsent: Option<u8>,
    /// When the next request may go out; see [`SEND_INTERVAL`].
    next_send: Instant,
}

impl SliderValue {
    pub(crate) fn new(value: u8, now: Instant) -> Self {
        Self {
            value,
            settle_until: None,
            unsent: None,
            next_send: now,
        }
    }

    /// Take `value` as the setting now and hold the echo off until the write comes back;
    /// the request itself waits for [`Self::send`].
    pub(crate) fn take(&mut self, value: u8, now: Instant) {
        self.value = value;
        self.settle_until = Some(now + STEP_ECHO_SETTLE);
        self.unsent = Some(value);
    }

    /// The value to ask bmc for, taken since the last request, if any.
    pub(crate) fn send(&mut self, now: Instant) -> Option<u8> {
        let value = self.unsent.take()?;
        self.next_send = now + SEND_INTERVAL;
        self.settle_until = Some(now + STEP_ECHO_SETTLE);
        Some(value)
    }

    /// [`Self::send`] once the throttle allows. A still finger raises no event,
    /// so a value held back waits for [`Self::next_send`].
    pub(crate) fn send_when_due(&mut self, now: Instant) -> Option<u8> {
        if now >= self.next_send {
            self.send(now)
        } else {
            None
        }
    }

    /// When a request held back by the throttle comes due, if one is.
    pub(crate) fn next_send(&self) -> Option<Instant> {
        self.unsent.map(|_| self.next_send)
    }

    /// Whether a value bmc reports must be dropped: our own write's echo may still be on its way.
    pub(crate) fn echo_blocked(&self, now: Instant) -> bool {
        self.settle_until.is_some_and(|until| now < until)
    }

    /// Take the value bmc reports, unless it may be our own write's echo;
    /// whether the value changed.
    pub(crate) fn on_report(&mut self, value: u8, now: Instant) -> bool {
        if self.echo_blocked(now) || value == self.value {
            return false;
        }
        self.value = value;
        true
    }
}
