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

use std::time::Duration;

use super::{ease_out_cubic, progress};

/// How long the finger rests before the ring shows, so a tap never flashes it.
const RING_DELAY: Duration = Duration::from_millis(200);
/// How long the ring takes to drain after an early release.
const DRAIN: Duration = Duration::from_millis(300);
/// How long a completed ring stays full, so the completion reads.
const DONE: Duration = Duration::from_millis(300);

/// One frame of a hold under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldSample {
    /// How full the ring is, while it shows: not before the finger has rested a moment,
    /// nor once a completed ring has stood full.
    pub ring: Option<f32>,
}

/// How long a hold takes, checked once when made, so it can be a constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldLength {
    ring: Duration,
}

impl HoldLength {
    /// Creates a `HoldLength` whose ring fills for `ring`, after the delay before it shows.
    /// `None` for a ring that takes no time.
    #[must_use]
    pub const fn from_ring(ring: Duration) -> Option<Self> {
        if ring.is_zero() {
            None
        } else {
            Some(Self { ring })
        }
    }

    /// Creates a `HoldLength` that completes `total` after the finger came down,
    /// including the delay before the ring shows.
    /// `None` when `total` is no longer than that delay, which leaves the ring no time to fill;
    /// in a `const`, `.expect()` turns that into a compile error.
    #[must_use]
    pub const fn from_total(total: Duration) -> Option<Self> {
        match total.checked_sub(RING_DELAY) {
            Some(ring) => Self::from_ring(ring),
            None => None,
        }
    }

    /// From the finger coming down to the hold completing.
    const fn total(self) -> Duration {
        RING_DELAY.saturating_add(self.ring)
    }
}

/// A finger resting on a hold control, shown as a ring filling around its icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    length: HoldLength,
    started: Duration,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Holding,
    Draining { from: f32, since: Duration },
    Completed { at: Duration },
}

impl Hold {
    /// Creates a `Hold` for a finger that came down at `now`.
    #[must_use]
    pub const fn new(length: HoldLength, now: Duration) -> Self {
        Self {
            length,
            started: now,
            phase: Phase::Holding,
        }
    }

    /// True on the first call at or after the hold completes, which is when the control acts.
    #[must_use = "a completed hold is the control's action"]
    pub fn poll(&mut self, now: Duration) -> bool {
        let completes_at = self.completes_at();
        if self.phase == Phase::Holding && now >= completes_at {
            self.phase = Phase::Completed { at: completes_at };
            return true;
        }
        false
    }

    /// The finger left at `now`. True when it let go before the hold completed;
    /// a completion not yet polled is left for `poll` to report.
    #[must_use = "an early release shakes the control"]
    pub fn release(&mut self, now: Duration) -> bool {
        if self.phase != Phase::Holding || now >= self.completes_at() {
            return false;
        }
        self.phase = Phase::Draining {
            from: self.ring(now).unwrap_or(0.0),
            since: now,
        };
        true
    }

    #[must_use]
    pub fn sample(&self, now: Duration) -> HoldSample {
        HoldSample {
            ring: self.ring(now),
        }
    }

    /// How full the ring is at `now`, clockwise from the top, while it shows.
    #[must_use]
    pub fn ring(&self, now: Duration) -> Option<f32> {
        match self.phase {
            Phase::Holding => {
                let ring_from = self.started.saturating_add(RING_DELAY);
                (now >= ring_from).then(|| progress(ring_from, now, self.length.ring))
            }
            Phase::Draining { from, since } => {
                let drained = ease_out_cubic(progress(since, now, DRAIN));
                (from > 0.0 && drained < 1.0).then_some(from * (1.0 - drained))
            }
            Phase::Completed { at } => (now.saturating_sub(at) < DONE).then_some(1.0),
        }
    }

    /// While the finger rests, how long until the hold completes, for the hint's countdown.
    #[must_use]
    pub fn left(&self, now: Duration) -> Option<Duration> {
        (self.phase == Phase::Holding).then(|| self.completes_at().saturating_sub(now))
    }

    /// Whether a frame later than `now` would draw it differently.
    #[must_use]
    pub fn moving(&self, now: Duration) -> bool {
        match self.phase {
            Phase::Holding => true,
            Phase::Draining { from, since } => from > 0.0 && now.saturating_sub(since) < DRAIN,
            Phase::Completed { at } => now.saturating_sub(at) < DONE,
        }
    }

    fn completes_at(&self) -> Duration {
        self.started.saturating_add(self.length.total())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{DONE, DRAIN, Hold, HoldLength, RING_DELAY};

    const HALF_RING: Duration = Duration::from_secs(1);
    const RING: Duration = Duration::from_secs(2);
    const BEFORE_THE_RING: Duration = Duration::from_millis(100);
    const ONE_MS: Duration = Duration::from_millis(1);
    /// When the finger came down: far from zero, so a sample that ignores the start shows.
    const DOWN: Duration = Duration::from_secs(3_600);

    fn held() -> Hold {
        Hold::new(
            HoldLength::from_ring(RING).expect("BUG: a ring takes time"),
            DOWN,
        )
    }

    /// `after` past the finger coming down.
    fn at(after: Duration) -> Duration {
        DOWN + after
    }

    #[test]
    fn a_hold_lasting_its_whole_time_completes_then() {
        let length = HoldLength::from_total(RING_DELAY + RING).expect("BUG: longer than the delay");
        let mut hold = Hold::new(length, DOWN);
        assert!(hold.poll(at(RING_DELAY + RING)));
    }

    #[test]
    fn a_hold_no_longer_than_the_ring_delay_is_refused() {
        assert_eq!(HoldLength::from_total(RING_DELAY), None);
    }

    #[test]
    fn a_ring_taking_no_time_is_refused() {
        assert_eq!(HoldLength::from_ring(Duration::ZERO), None);
    }

    #[test]
    fn a_hold_sampled_after_an_idle_stretch_counts_from_its_press() {
        let mut hold = held();
        assert!(
            !hold.poll(at(BEFORE_THE_RING)),
            "the clock's age is not time held"
        );
    }

    #[test]
    fn the_ring_stays_hidden_through_a_tap() {
        assert_eq!(held().ring(at(RING_DELAY.saturating_sub(ONE_MS))), None);
    }

    #[test]
    fn the_ring_shows_once_the_finger_rests() {
        assert_eq!(held().ring(at(RING_DELAY)), Some(0.0));
    }

    #[test]
    fn a_hold_rested_through_completes_once() {
        let mut hold = held();
        assert!(!hold.poll(at((RING_DELAY + RING).saturating_sub(ONE_MS))));
        assert!(
            hold.poll(at(RING_DELAY + RING)),
            "completes when it reaches the end"
        );
        assert!(
            !hold.poll(at(RING_DELAY + RING + ONE_MS)),
            "completes only once"
        );
    }

    #[test]
    fn a_completed_ring_shows_full_then_ends() {
        let mut hold = held();
        let completes = at(RING_DELAY + RING);
        let _ = hold.poll(completes);
        assert_eq!(hold.ring(completes), Some(1.0));
        assert_eq!(hold.ring(completes + DONE), None);
        assert!(!hold.moving(completes + DONE));
    }

    #[test]
    fn a_completion_polled_late_stands_full_from_when_it_completed() {
        let mut hold = held();
        let completes = at(RING_DELAY + RING);
        assert!(hold.poll(completes + DONE));
        assert_eq!(hold.ring(completes + DONE), None);
    }

    #[test]
    fn the_countdown_shows_the_time_left_of_the_ring() {
        assert_eq!(held().left(at(RING_DELAY + HALF_RING)), Some(HALF_RING));
    }

    #[test]
    fn an_early_release_is_reported() {
        assert!(held().release(at(RING_DELAY)));
    }

    #[test]
    fn a_release_after_completion_is_not_early() {
        let mut hold = held();
        let _ = hold.poll(at(RING_DELAY + RING));
        assert!(!hold.release(at(RING_DELAY + RING)));
    }

    #[test]
    fn a_release_past_completion_leaves_the_action_to_poll() {
        let mut hold = held();
        let late = at(RING_DELAY + RING + ONE_MS);
        assert!(!hold.release(late));
        assert!(hold.poll(late));
    }

    #[test]
    fn an_early_release_drains_the_ring_from_where_it_was() {
        let mut hold = held();
        let released = at(RING_DELAY + HALF_RING);
        let _ = hold.release(released);
        let at_release = hold.ring(released).expect("BUG: half a ring to drain");
        assert!(
            (at_release - 0.5).abs() < 0.01,
            "drains from half, got {at_release}"
        );
    }

    #[test]
    fn a_drained_ring_ends() {
        let mut hold = held();
        let released = at(RING_DELAY + HALF_RING);
        let _ = hold.release(released);
        assert_eq!(hold.ring(released + DRAIN), None);
        assert!(!hold.moving(released + DRAIN));
    }

    #[test]
    fn a_release_before_the_ring_shows_draws_nothing() {
        let mut hold = held();
        let released = at(BEFORE_THE_RING);
        let _ = hold.release(released);
        assert_eq!(hold.ring(released), None);
        assert!(!hold.moving(released), "no ring to drain");
    }
}
