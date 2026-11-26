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

//! What a tile shares for a value it sets with − and + around a bar, such as a brightness or a position.

use bmc_wasm_sdk::*;
use home_assistant::format::with_unit;

/// − and + move a percentage to the next multiple of this.
pub const STEP: u8 = 10;
const FULL: u8 = 100;
/// A value Home Assistant does not report, such as the brightness of a light that is on.
pub const UNREPORTED: &str = "\u{2013}";

/// What is shown: what the user asked for while Home Assistant has yet to confirm it,
/// else what Home Assistant reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown<T> {
    /// None while Home Assistant reports none, such as for a light that is off.
    pub value: Option<T>,
    /// Drawn faint: a value from a run of − and + taps until Home Assistant confirms it.
    /// One the finger picked outright is not, so a tap on the track or a preset does not flicker.
    pub faint: bool,
}

impl<T> Shown<T> {
    #[must_use]
    pub fn over(reported: Option<T>, wanted: Option<T>, by_taps: bool) -> Self {
        match wanted {
            Some(value) => Self {
                value: Some(value),
                faint: by_taps,
            },
            None => Self {
                value: reported,
                faint: false,
            },
        }
    }
}

/// The next multiple of [`STEP`] above `percent`, up to 100.
#[must_use]
pub fn step_up(percent: u8) -> u8 {
    ((percent / STEP + 1) * STEP).min(FULL)
}

/// The next multiple of [`STEP`] below `percent`, down to 0.
#[must_use]
pub fn step_down(percent: u8) -> u8 {
    percent.saturating_sub(1) / STEP * STEP
}

/// `share` of the way from 0 to 100 %, in whole percent.
#[must_use]
pub fn percent_of(share: f32) -> u8 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=100 first"
    )]
    let percent = (share * 100.0).round().clamp(0.0, f32::from(FULL)) as u8;
    percent
}

/// The share of the way from 0 to 100 % that `percent` is.
#[must_use]
pub fn share_of(percent: u8) -> f32 {
    f32::from(percent) / f32::from(FULL)
}

/// A percentage as a pending request holds it, in whole percent.
#[must_use]
pub fn whole_percent(number: f32) -> u8 {
    percent_of(number / 100.0)
}

#[must_use]
pub fn percent_text(percent: u8) -> String {
    with_unit(fmt!("{percent}"), Some("%"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bmc_wasm_sdk::wasm_test;

    #[wasm_test]
    fn a_percentage_reads_back_from_its_share() {
        for percent in [0, 1, 42, 99, 100] {
            assert_eq!(percent_of(share_of(percent)), percent);
        }
        assert!((share_of(50) - 0.5).abs() < f32::EPSILON);
    }

    #[wasm_test]
    fn a_step_lands_on_the_next_ten_and_stops_at_the_ends() {
        for (from, up, down) in [
            (0, 10, 0),
            (1, 10, 0),
            (42, 50, 40),
            (50, 60, 40),
            (95, 100, 90),
            (100, 100, 90),
        ] {
            assert_eq!((step_up(from), step_down(from)), (up, down), "{from}");
        }
    }
}
