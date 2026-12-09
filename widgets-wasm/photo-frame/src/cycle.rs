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

//! Which photo is up and for how long.

use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cycle {
    index: usize,
    shown_ms: u32,
}

impl Cycle {
    pub const START: Self = Self {
        index: 0,
        shown_ms: 0,
    };

    /// The photo shown. An index past a list that has since shrunk restarts
    /// at the first photo.
    #[must_use]
    pub fn index(self, count: NonZeroUsize) -> usize {
        if self.index < count.get() {
            self.index
        } else {
            0
        }
    }

    /// Account for display time without changing the photo.
    #[must_use]
    pub fn elapse(self, elapsed_ms: u32) -> Self {
        Self {
            shown_ms: self.shown_ms.saturating_add(elapsed_ms),
            ..self
        }
    }

    #[must_use]
    fn is_due(self, interval_ms: u32) -> bool {
        self.shown_ms >= interval_ms
    }

    /// Account for `elapsed_ms` of display time.
    ///
    /// Moves on by one photo at most, however long the gap:
    /// a widget back from an hour off-scene shows the next photo,
    /// not one the clock picked.
    #[must_use]
    pub fn tick(self, elapsed_ms: u32, interval_ms: u32, count: NonZeroUsize) -> Self {
        let cycle = self.elapse(elapsed_ms);
        if cycle.is_due(interval_ms) {
            cycle.next(count)
        } else {
            cycle
        }
    }

    #[must_use]
    pub fn next(self, count: NonZeroUsize) -> Self {
        Self {
            index: (self.index(count) + 1) % count.get(),
            shown_ms: 0,
        }
    }

    #[must_use]
    pub fn previous(self, count: NonZeroUsize) -> Self {
        Self {
            index: (self.index(count) + count.get() - 1) % count.get(),
            shown_ms: 0,
        }
    }

    /// Another index, keeping the time already shown.
    #[must_use]
    pub fn moved_to(self, index: usize) -> Self {
        Self { index, ..self }
    }

    /// Keep the photo and give it a full interval again.
    #[must_use]
    pub fn restart(self) -> Self {
        Self {
            shown_ms: 0,
            ..self
        }
    }

    #[must_use]
    pub fn remaining_ms(self, interval_ms: u32) -> u32 {
        interval_ms.saturating_sub(self.shown_ms)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use bmc_wasm_sdk::wasm_test;

    use super::Cycle;

    const INTERVAL_MS: u32 = 10_000;
    const COUNT: NonZeroUsize = NonZeroUsize::new(3).expect("BUG: three is not zero");
    const ONE: NonZeroUsize = NonZeroUsize::MIN;

    #[wasm_test]
    fn photo_stays_up_until_its_interval_has_passed() {
        let cycle = Cycle::START.tick(INTERVAL_MS - 1, INTERVAL_MS, COUNT);

        assert_eq!(cycle.index(COUNT), 0);
    }

    #[wasm_test]
    fn photo_changes_once_its_interval_has_passed() {
        let cycle =
            Cycle::START
                .tick(INTERVAL_MS - 1, INTERVAL_MS, COUNT)
                .tick(1, INTERVAL_MS, COUNT);

        assert_eq!(cycle.index(COUNT), 1);
    }

    #[wasm_test]
    fn slideshow_wraps_to_the_first_photo_after_the_last() {
        let last = Cycle::START.next(COUNT).next(COUNT);

        assert_eq!(last.tick(INTERVAL_MS, INTERVAL_MS, COUNT).index(COUNT), 0);
    }

    #[wasm_test]
    fn long_gap_advances_by_a_single_photo() {
        let cycle = Cycle::START.tick(INTERVAL_MS * 5, INTERVAL_MS, COUNT);

        assert_eq!(cycle.index(COUNT), 1);
    }

    // The operator shortening the interval should not have to wait out the old one.
    #[wasm_test]
    fn shortened_interval_applies_to_the_photo_already_shown() {
        let shown_5s = Cycle::START.tick(5_000, INTERVAL_MS, COUNT);

        assert_eq!(shown_5s.tick(0, 3_000, COUNT).index(COUNT), 1);
    }

    #[wasm_test]
    fn new_photo_gets_a_full_interval() {
        let cycle = Cycle::START.tick(INTERVAL_MS * 5, INTERVAL_MS, COUNT);

        assert_eq!(cycle.remaining_ms(INTERVAL_MS), INTERVAL_MS);
    }

    #[wasm_test]
    fn stepped_to_photo_gets_a_full_interval() {
        let cycle = Cycle::START.tick(4_000, INTERVAL_MS, COUNT).next(COUNT);

        assert_eq!(cycle.remaining_ms(INTERVAL_MS), INTERVAL_MS);
    }

    #[wasm_test]
    fn remaining_time_counts_down_as_the_photo_is_shown() {
        let cycle = Cycle::START.tick(4_000, INTERVAL_MS, COUNT);

        assert_eq!(cycle.remaining_ms(INTERVAL_MS), 6_000);
    }

    #[wasm_test]
    fn previous_from_the_first_photo_wraps_to_the_last() {
        assert_eq!(Cycle::START.previous(COUNT).index(COUNT), 2);
    }

    #[wasm_test]
    fn previous_steps_back_one_photo() {
        let at_third = Cycle::START.next(COUNT).next(COUNT);

        assert_eq!(at_third.previous(COUNT).index(COUNT), 1);
    }

    #[wasm_test]
    fn previous_gives_the_photo_a_full_interval() {
        let cycle = Cycle::START.tick(4_000, INTERVAL_MS, COUNT).previous(COUNT);

        assert_eq!(cycle.remaining_ms(INTERVAL_MS), INTERVAL_MS);
    }

    #[wasm_test]
    fn restart_gives_the_same_photo_a_full_interval() {
        let cycle = Cycle::START
            .next(COUNT)
            .tick(4_000, INTERVAL_MS, COUNT)
            .restart();

        assert_eq!(
            (cycle.index(COUNT), cycle.remaining_ms(INTERVAL_MS)),
            (1, INTERVAL_MS)
        );
    }

    #[wasm_test]
    fn index_past_a_shrunk_list_restarts_at_the_first_photo() {
        let at_third = Cycle::START.next(COUNT).next(COUNT);

        assert_eq!(at_third.index(ONE), 0);
    }

    #[wasm_test]
    fn next_after_the_list_shrank_starts_from_the_first_photo() {
        let four = NonZeroUsize::new(4).expect("BUG: four is not zero");
        let two = NonZeroUsize::new(2).expect("BUG: two is not zero");
        let at_fourth = Cycle::START.previous(four);

        assert_eq!(at_fourth.next(two).index(two), 1);
    }

    #[wasm_test]
    fn elapsed_time_alone_never_changes_the_photo() {
        let cycle = Cycle::START.elapse(INTERVAL_MS * 2);

        assert_eq!((cycle.index(COUNT), cycle.is_due(INTERVAL_MS)), (0, true));
    }
}
