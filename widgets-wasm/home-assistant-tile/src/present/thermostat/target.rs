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

//! A thermostat's target row: one value − and + step within its bounds, sent once the taps stop.

use home_assistant::ServiceCall;
use home_assistant::domain::Bounds;
use home_assistant::format::trimmed_decimals;

use super::TARGET;
use crate::interaction::pending::{Pending, Request, Timing};
use crate::view::blocks::stepper::{Ends, Stepper, Touched, Track};

/// Places a value is counted in while it steps, finer than Home Assistant reports one,
/// so the next multiple of a step is whole-number arithmetic.
const COUNTED_DECIMALS: u32 = 3;

/// How far a target moves at a time, and the places it is shown and sent with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    size: f64,
    decimals: u32,
}

/// Which way − or + moves a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Down,
    Up,
}

impl Step {
    /// A step of `size`, with as many places as it has;
    /// none for a size that is not positive, or finer than the millionths a number is written to.
    pub(super) fn new(size: f64) -> Option<Self> {
        let decimals = trimmed_decimals(size, f64::DIGITS);
        (size.is_finite() && rounded(size, decimals) > 0.0).then_some(Self { size, decimals })
    }

    pub(super) fn decimals(self) -> u32 {
        self.decimals
    }

    /// The multiple of the step next to `from` in `direction`,
    /// so a target set elsewhere between two steps gets back on them without skipping one.
    pub(super) fn next(self, from: f64, direction: Direction) -> f64 {
        let scale = 10_f64.powi(self.decimals.max(COUNTED_DECIMALS).cast_signed());
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a target and a step on at most six places fit an i64 many times over"
        )]
        let (at, size) = (
            (from * scale).round() as i64,
            (self.size * scale).round() as i64,
        );
        let multiple = match direction {
            Direction::Up => (at.div_euclid(size) + 1) * size,
            Direction::Down => (at - 1).div_euclid(size) * size,
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "far below the 2^53 an f64 holds exactly"
        )]
        rounded(multiple as f64 / scale, self.decimals)
    }
}

/// One target to step, such as a temperature.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Steps {
    value: f64,
    step: Step,
    bounds: Bounds,
    /// Drawn faint: a value from a run of − and + until Home Assistant confirms it.
    faint: bool,
    text: String,
}

impl Steps {
    /// The target asked for until Home Assistant confirms it, else the `reported` one; none without either.
    /// It moves by `step` within `bounds`, and reads as `text` writes it.
    pub(super) fn shown(
        pending: &Pending,
        reported: Option<f64>,
        step: Step,
        bounds: Bounds,
        text: impl FnOnce(f64) -> String,
    ) -> Option<Self> {
        let asked = pending
            .number(TARGET)
            .map(|asked| rounded(f64::from(asked), step.decimals));
        let value = asked.or(reported)?;
        Some(Self {
            value,
            step,
            bounds: inward(bounds, step),
            faint: pending.asked_by_taps(TARGET),
            text: text(value),
        })
    }

    /// − value +, each sign enabled where the tile `can_act` and the value has room to move that way.
    fn stepper(&self, can_act: bool, width: f32) -> Stepper {
        Stepper {
            key: TARGET.name().to_owned(),
            ends: Ends::Signs,
            down: can_act && self.bounds.min.is_none_or(|min| self.value > min),
            up: can_act && self.bounds.max.is_none_or(|max| self.value < max),
            pending: self.faint,
            track: Track::Value(self.text.clone()),
            width,
        }
    }

    /// The target a step from the `touched` sign moves to, sent once the taps stop through `call`,
    /// which takes it and its places; none where it would not move.
    fn asked(
        &self,
        touched: Touched,
        call: impl FnOnce(f64, u32) -> ServiceCall,
    ) -> Option<Request> {
        let direction = match touched {
            Touched::Up => Direction::Up,
            Touched::Down => Direction::Down,
            Touched::Set(_) => return None,
        };
        let next = stepped(self.value, self.step, direction, self.bounds);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a target, held to its step's places when read back"
        )]
        let shown = next as f32;
        ((next - self.value).abs() > f64::EPSILON).then(|| {
            Request::number(
                TARGET,
                shown,
                call(next, self.step.decimals),
                Timing::AfterTaps,
            )
        })
    }
}

/// The target row: one target to step, or a value to show as it is, such as _Off_.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Target {
    Steps(Steps),
    Shows(String),
}

impl Target {
    pub(super) fn stepper(&self, can_act: bool, width: f32) -> Stepper {
        match self {
            Self::Steps(steps) => steps.stepper(can_act, width),
            Self::Shows(text) => Stepper {
                key: TARGET.name().to_owned(),
                ends: Ends::Signs,
                down: false,
                up: false,
                pending: false,
                track: Track::Value(text.clone()),
                width,
            },
        }
    }

    /// What a step from the `touched` sign asks for through `call`; none from a value shown as it is.
    pub(super) fn asked(
        &self,
        touched: Touched,
        call: impl FnOnce(f64, u32) -> ServiceCall,
    ) -> Option<Request> {
        match self {
            Self::Steps(steps) => steps.asked(touched, call),
            Self::Shows(_) => None,
        }
    }
}

/// `bounds` narrowed to the nearest values on `step`'s places inside them,
/// so a target never leaves the range the device reports, yet reaches a bound between two steps.
/// A minimum of 44.6 °F with a step of 1 °F becomes 45: clamped to 44.6, a target would go out as 45
/// and leave − enabled, and a maximum of 89.6 would send 90.
/// A minimum of 43.3 °C with a step of 0.5 °C stays: − from 44 goes to 43.5, then 43.3.
pub(super) fn inward(bounds: Bounds, step: Step) -> Bounds {
    let decimals = step.decimals;
    let place = 10_f64.powi(-decimals.cast_signed());
    Bounds {
        min: bounds.min.map(|min| {
            let near = rounded(min, decimals);
            if near < min {
                rounded(near + place, decimals)
            } else {
                near
            }
        }),
        max: bounds.max.map(|max| {
            let near = rounded(max, decimals);
            if near > max {
                rounded(near - place, decimals)
            } else {
                near
            }
        }),
    }
}

/// The next multiple of `step` from `from` in `direction`, within `bounds`;
/// a missing bound does not limit it, and of two crossed bounds the minimum wins.
pub(super) fn stepped(from: f64, step: Step, direction: Direction, bounds: Bounds) -> f64 {
    let mut target = step.next(from, direction);
    if let Some(max) = bounds.max {
        target = target.min(max);
    }
    if let Some(min) = bounds.min {
        target = target.max(min);
    }
    target
}

pub(super) fn rounded(value: f64, decimals: u32) -> f64 {
    let scale = 10_f64.powi(decimals.cast_signed());
    (value * scale).round() / scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use bmc_wasm_sdk::wasm_test;

    #[wasm_test]
    fn of_two_bounds_narrowed_past_each_other_the_minimum_wins() {
        let whole = step(1.0);
        let crossed = inward(
            Bounds {
                min: Some(44.6),
                max: Some(44.9),
            },
            whole,
        );
        assert_eq!(
            crossed,
            Bounds {
                min: Some(45.0),
                max: Some(44.0)
            }
        );
        assert_eq!(stepped(44.7, whole, Direction::Up, crossed), 45.0);
    }

    #[wasm_test]
    fn a_bound_between_two_steps_is_reached_on_the_steps_places() {
        let half = step(0.5);
        let bounds = inward(
            Bounds {
                min: Some(43.3),
                max: None,
            },
            half,
        );
        assert_eq!(stepped(43.5, half, Direction::Down, bounds), 43.3);
    }

    fn step(size: f64) -> Step {
        Step::new(size).expect("BUG: a test steps by a positive size")
    }

    fn next(from: f64, size: f64) -> (f64, f64) {
        let step = step(size);
        (
            step.next(from, Direction::Down),
            step.next(from, Direction::Up),
        )
    }

    #[wasm_test]
    fn a_step_takes_as_many_places_as_its_size_has() {
        assert_eq!(step(5.0).decimals(), 0);
        assert_eq!(step(0.5).decimals(), 1);
        assert_eq!(step(0.25).decimals(), 2);
    }

    #[wasm_test]
    fn no_step_is_made_of_a_size_that_could_not_move_a_target() {
        for size in [0.0, -0.5, 0.000_000_1, f64::NAN, f64::INFINITY] {
            assert_eq!(Step::new(size), None, "{size}");
        }
    }

    #[wasm_test]
    fn a_value_between_steps_moves_to_the_next_multiple_either_way() {
        assert_eq!(next(42.0, 5.0), (40.0, 45.0));
        assert_eq!(next(21.1, 0.5), (21.0, 21.5));
    }

    #[wasm_test]
    fn a_value_on_a_step_moves_a_whole_step() {
        assert_eq!(next(45.0, 5.0), (40.0, 50.0));
        assert_eq!(next(21.5, 0.5), (21.0, 22.0));
        assert_eq!(next(68.0, 0.25), (67.75, 68.25));
    }

    #[wasm_test]
    fn a_step_that_floats_cannot_hold_exactly_still_moves_one_place() {
        assert_eq!(next(21.3, 0.1), (21.2, 21.4));
        assert_eq!(next(0.7, 0.1), (0.6, 0.8));
    }

    #[wasm_test]
    fn a_value_below_zero_steps_the_same_way() {
        assert_eq!(next(-2.3, 0.5), (-2.5, -2.0));
        assert_eq!(next(-2.5, 0.5), (-3.0, -2.0));
    }

    #[wasm_test]
    fn the_finest_step_still_moves_a_target() {
        let finest = step(0.000_001);
        assert_eq!(finest.next(21.0, Direction::Up), 21.000_001);
    }

    #[wasm_test]
    fn a_bound_off_the_step_stops_a_value_snapped_past_it() {
        let step = step(5.0);
        let bounds = Bounds {
            min: Some(37.0),
            max: Some(48.0),
        };
        assert_eq!(stepped(42.0, step, Direction::Up, bounds), 45.0);
        assert_eq!(stepped(46.0, step, Direction::Up, bounds), 48.0);
        assert_eq!(stepped(40.0, step, Direction::Down, bounds), 37.0);
    }
}
