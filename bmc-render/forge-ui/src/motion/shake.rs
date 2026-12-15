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

use std::f32::consts::TAU;
use std::time::Duration;

use super::progress;

const SHAKE: Duration = Duration::from_millis(320);
const SHAKE_PX: f32 = 6.0;
const SWINGS: f32 = 4.0;
/// How long the reason shows at full strength before it dims back.
const LIT: Duration = Duration::from_millis(600);
const DIM: Duration = Duration::from_millis(400);

/// One frame of a shake.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShakeSample {
    /// How far sideways to draw the control, in pixels.
    pub offset: f32,
    /// How lit the reason is, from 1 (full strength) back to 0 (its resting look).
    pub emphasis: f32,
}

/// The control's "no": a sideways shake dying out while its reason lights up.
/// A press on a disabled control starts one, and so does a hold let go early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shake {
    started: Duration,
}

impl Shake {
    /// Creates a `Shake` starting at `now`.
    #[must_use]
    pub const fn new(now: Duration) -> Self {
        Self { started: now }
    }

    /// How far sideways to draw the control at `now`, in pixels.
    #[must_use]
    pub fn offset(&self, now: Duration) -> f32 {
        let t = progress(self.started, now, SHAKE);
        SHAKE_PX * (TAU * SWINGS * t).sin() * (1.0 - t)
    }

    /// How lit the reason is at `now`, from 1 (full strength) back to 0 (its resting look).
    #[must_use]
    pub fn emphasis(&self, now: Duration) -> f32 {
        1.0 - progress(self.started.saturating_add(LIT), now, DIM)
    }

    #[must_use]
    pub fn sample(&self, now: Duration) -> ShakeSample {
        ShakeSample {
            offset: self.offset(now),
            emphasis: self.emphasis(now),
        }
    }

    /// Whether a frame later than `now` would draw it differently.
    #[must_use]
    pub fn moving(&self, now: Duration) -> bool {
        now.saturating_sub(self.started) < LIT.saturating_add(DIM)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{DIM, LIT, SHAKE, SHAKE_PX, Shake};

    /// When the shake started: far from zero, so a sample that ignores the start shows.
    const START: Duration = Duration::from_secs(3_600);

    fn after(elapsed: Duration) -> Duration {
        START + elapsed
    }

    #[test]
    fn the_shake_swings_sideways() {
        let shake = Shake::new(START);
        let widest = (0..SHAKE.as_millis())
            .map(|ms| {
                let ms = u64::try_from(ms).expect("BUG: a shake lasts milliseconds");
                shake.offset(after(Duration::from_millis(ms))).abs()
            })
            .fold(0.0, f32::max);
        assert!(widest > SHAKE_PX / 2.0, "swings at most {widest} px");
    }

    #[test]
    fn the_shake_comes_to_rest() {
        assert_eq!(Shake::new(START).offset(after(SHAKE)), 0.0);
    }

    #[test]
    fn the_reason_stays_lit_before_it_dims() {
        assert_eq!(
            Shake::new(START).emphasis(after(LIT.saturating_sub(Duration::from_millis(1)))),
            1.0
        );
    }

    #[test]
    fn the_reason_dims_back_and_the_shake_ends() {
        let shake = Shake::new(START);
        assert_eq!(shake.emphasis(after(LIT + DIM)), 0.0);
        assert!(!shake.moving(after(LIT + DIM)));
    }
}
