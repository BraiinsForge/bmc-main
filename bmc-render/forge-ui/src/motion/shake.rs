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

use super::progress;

const SHAKE_MS: u32 = 320;
const SHAKE_PX: f32 = 6.0;
const SWINGS: f32 = 4.0;
/// How long the reason shows at full strength before it dims back.
const LIT_MS: u32 = 600;
const DIM_MS: u32 = 400;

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shake {
    elapsed_ms: u32,
}

impl Shake {
    pub fn advance(&mut self, delta_ms: u32) {
        self.elapsed_ms = self.elapsed_ms.saturating_add(delta_ms);
    }

    /// How far sideways to draw the control this frame, in pixels.
    #[must_use]
    pub fn offset(&self) -> f32 {
        let t = progress(self.elapsed_ms, SHAKE_MS);
        SHAKE_PX * (TAU * SWINGS * t).sin() * (1.0 - t)
    }

    /// How lit the reason is, from 1 (full strength) back to 0 (its resting look).
    #[must_use]
    pub fn emphasis(&self) -> f32 {
        if self.elapsed_ms < LIT_MS {
            1.0
        } else {
            1.0 - progress(self.elapsed_ms - LIT_MS, DIM_MS)
        }
    }

    #[must_use]
    pub fn sample(&self) -> ShakeSample {
        ShakeSample {
            offset: self.offset(),
            emphasis: self.emphasis(),
        }
    }

    /// Whether a later frame would draw it differently.
    #[must_use]
    pub fn moving(&self) -> bool {
        self.elapsed_ms < LIT_MS + DIM_MS
    }
}

#[cfg(test)]
mod tests {
    use super::{DIM_MS, LIT_MS, SHAKE_MS, SHAKE_PX, Shake};

    fn after(elapsed_ms: u32) -> Shake {
        let mut shake = Shake::default();
        shake.advance(elapsed_ms);
        shake
    }

    #[test]
    fn the_shake_swings_sideways() {
        let widest = (0..SHAKE_MS)
            .map(|ms| after(ms).offset().abs())
            .fold(0.0, f32::max);
        assert!(widest > SHAKE_PX / 2.0, "swings at most {widest} px");
    }

    #[test]
    fn the_shake_comes_to_rest() {
        assert_eq!(after(SHAKE_MS).offset(), 0.0);
    }

    #[test]
    fn the_reason_stays_lit_before_it_dims() {
        assert_eq!(after(LIT_MS - 1).emphasis(), 1.0);
    }

    #[test]
    fn the_reason_dims_back_and_the_shake_ends() {
        let shake = after(LIT_MS + DIM_MS);
        assert_eq!(shake.emphasis(), 0.0);
        assert!(!shake.moving());
    }
}
