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

use std::num::NonZeroU32;

use super::{ease_out_cubic, progress};

/// How long the finger rests before the ring shows, so a tap never flashes it.
const RING_DELAY_MS: u32 = 200;
/// How long the ring takes to drain after an early release.
const DRAIN_MS: u32 = 300;
/// How long a completed ring stays full, so the completion reads.
const DONE_MS: u32 = 300;

/// One frame of a hold under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldSample {
    /// How full the ring is, while it shows: not before the finger has rested a moment,
    /// nor once a completed ring has stood full.
    pub ring: Option<f32>,
}

/// A finger resting on a hold control, shown as a ring filling around its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    ring_ms: NonZeroU32,
    phase: Phase,
    elapsed_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Holding,
    Draining { from: f32 },
    Completed,
}

impl Hold {
    /// Creates a `Hold` that completes once the ring has filled for `ring_ms`,
    /// after the delay before the ring shows.
    #[must_use]
    pub const fn from_ring_ms(ring_ms: NonZeroU32) -> Self {
        Self {
            ring_ms,
            phase: Phase::Holding,
            elapsed_ms: 0,
        }
    }

    /// Creates a `Hold` that completes `total_ms` after the finger came down,
    /// including the delay before the ring shows.
    /// `None` when `total_ms` is no longer than that delay, which leaves the ring no time to fill;
    /// in a `const`, `.expect()` turns that into a compile error.
    #[must_use]
    pub const fn from_total_ms(total_ms: u32) -> Option<Self> {
        match NonZeroU32::new(total_ms.saturating_sub(RING_DELAY_MS)) {
            Some(ring_ms) => Some(Self::from_ring_ms(ring_ms)),
            None => None,
        }
    }

    /// Moves time on; true on the step the hold completes, which is when the control acts.
    #[must_use = "a completed hold is the control's action"]
    pub fn advance(&mut self, delta_ms: u32) -> bool {
        self.elapsed_ms = self.elapsed_ms.saturating_add(delta_ms);
        let completes_at = RING_DELAY_MS.saturating_add(self.ring_ms.get());
        if self.phase == Phase::Holding && self.elapsed_ms >= completes_at {
            self.phase = Phase::Completed;
            self.elapsed_ms -= completes_at;
            return true;
        }
        false
    }

    /// The finger left. True when it let go before the hold completed.
    #[must_use = "an early release shakes the control"]
    pub fn release(&mut self) -> bool {
        if self.phase != Phase::Holding {
            return false;
        }
        self.phase = Phase::Draining {
            from: self.ring().unwrap_or(0.0),
        };
        self.elapsed_ms = 0;
        true
    }

    #[must_use]
    pub fn sample(&self) -> HoldSample {
        HoldSample { ring: self.ring() }
    }

    /// How full the ring is, clockwise from the top, while it shows.
    #[must_use]
    pub fn ring(&self) -> Option<f32> {
        match self.phase {
            Phase::Holding => (self.elapsed_ms >= RING_DELAY_MS)
                .then(|| progress(self.elapsed_ms - RING_DELAY_MS, self.ring_ms.get())),
            Phase::Draining { from } => {
                let drained = ease_out_cubic(progress(self.elapsed_ms, DRAIN_MS));
                (from > 0.0 && drained < 1.0).then_some(from * (1.0 - drained))
            }
            Phase::Completed => (self.elapsed_ms < DONE_MS).then_some(1.0),
        }
    }

    /// While the finger rests, how long until the hold completes, for the hint's countdown.
    #[must_use]
    pub fn left_ms(&self) -> Option<u32> {
        (self.phase == Phase::Holding).then(|| {
            RING_DELAY_MS
                .saturating_add(self.ring_ms.get())
                .saturating_sub(self.elapsed_ms)
        })
    }

    /// Whether a later frame would draw it differently.
    #[must_use]
    pub fn moving(&self) -> bool {
        match self.phase {
            Phase::Holding => true,
            Phase::Draining { from } => from > 0.0 && self.elapsed_ms < DRAIN_MS,
            Phase::Completed => self.elapsed_ms < DONE_MS,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::{DONE_MS, DRAIN_MS, Hold, RING_DELAY_MS};

    const HALF_HOLD_MS: u32 = 1_000;
    const HOLD_MS: u32 = 2 * HALF_HOLD_MS;
    const BEFORE_THE_RING_MS: u32 = 100;

    fn held() -> Hold {
        Hold::from_ring_ms(NonZeroU32::new(HOLD_MS).expect("BUG: a hold lasts"))
    }

    fn advanced(mut hold: Hold, delta_ms: u32) -> Hold {
        let _ = hold.advance(delta_ms);
        hold
    }

    #[test]
    fn a_hold_lasting_its_whole_time_completes_then() {
        let mut hold =
            Hold::from_total_ms(RING_DELAY_MS + HOLD_MS).expect("BUG: longer than the ring delay");
        assert!(hold.advance(RING_DELAY_MS + HOLD_MS));
    }

    #[test]
    fn a_hold_no_longer_than_the_ring_delay_is_refused() {
        assert_eq!(Hold::from_total_ms(RING_DELAY_MS), None);
    }

    #[test]
    fn the_ring_stays_hidden_through_a_tap() {
        assert_eq!(advanced(held(), RING_DELAY_MS - 1).ring(), None);
    }

    #[test]
    fn the_ring_shows_once_the_finger_rests() {
        assert_eq!(advanced(held(), RING_DELAY_MS).ring(), Some(0.0));
    }

    #[test]
    fn a_hold_rested_through_completes_once() {
        let mut hold = held();
        assert!(!hold.advance(RING_DELAY_MS + HOLD_MS - 1));
        assert!(hold.advance(1), "completes on the step it reaches the end");
        assert!(!hold.advance(1), "completes only once");
    }

    #[test]
    fn a_completed_ring_shows_full_then_ends() {
        let mut hold = advanced(held(), RING_DELAY_MS + HOLD_MS);
        assert_eq!(hold.ring(), Some(1.0));
        let _ = hold.advance(DONE_MS);
        assert_eq!(hold.ring(), None);
        assert!(!hold.moving());
    }

    #[test]
    fn the_countdown_shows_the_time_left_of_the_ring() {
        let hold = advanced(held(), RING_DELAY_MS + HALF_HOLD_MS);
        assert_eq!(hold.left_ms(), Some(HALF_HOLD_MS));
    }

    #[test]
    fn an_early_release_is_reported() {
        let mut hold = advanced(held(), RING_DELAY_MS);
        assert!(hold.release());
    }

    #[test]
    fn a_release_after_completion_is_not_early() {
        let mut hold = advanced(held(), RING_DELAY_MS + HOLD_MS);
        assert!(!hold.release());
    }

    #[test]
    fn an_early_release_drains_the_ring_from_where_it_was() {
        let mut hold = advanced(held(), RING_DELAY_MS + HALF_HOLD_MS);
        let _ = hold.release();
        let at_release = hold.ring().expect("BUG: half a ring to drain");
        assert!(
            (at_release - 0.5).abs() < 0.01,
            "drains from half, got {at_release}"
        );
    }

    #[test]
    fn a_drained_ring_ends() {
        let mut hold = advanced(held(), RING_DELAY_MS + HALF_HOLD_MS);
        let _ = hold.release();
        let _ = hold.advance(DRAIN_MS);
        assert_eq!(hold.ring(), None);
        assert!(!hold.moving());
    }

    #[test]
    fn a_release_before_the_ring_shows_draws_nothing() {
        let mut hold = advanced(held(), BEFORE_THE_RING_MS);
        let _ = hold.release();
        assert_eq!(hold.ring(), None);
        assert!(!hold.moving(), "no ring to drain");
    }
}
