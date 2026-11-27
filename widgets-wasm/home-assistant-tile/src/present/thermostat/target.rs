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

use super::TARGET;
use crate::interaction::pending::{Pending, Request, Timing};
use crate::view::blocks::stepper::{Ends, Stepper, Touched, Track};

/// One target to step, such as a temperature.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Steps {
    value: f64,
    step: f64,
    decimals: u32,
    bounds: Bounds,
    /// Drawn faint: a value from a run of − and + until Home Assistant confirms it.
    faint: bool,
    text: String,
}

impl Steps {
    /// The target asked for until Home Assistant confirms it, else the `reported` one; none without either.
    /// It steps by `step` on `decimals` places within `bounds`, and reads as `text` writes it.
    pub(super) fn shown(
        pending: &Pending,
        reported: Option<f64>,
        (step, decimals): (f64, u32),
        bounds: Bounds,
        text: impl FnOnce(f64) -> String,
    ) -> Option<Self> {
        let asked = pending
            .number(TARGET)
            .map(|asked| rounded(f64::from(asked), decimals));
        let value = asked.or(reported)?;
        Some(Self {
            value,
            step,
            decimals,
            bounds: inward(bounds, decimals),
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
        let delta = match touched {
            Touched::Up => self.step,
            Touched::Down => -self.step,
            Touched::Set(_) => return None,
        };
        let next = stepped(self.value, delta, self.bounds, self.decimals);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a target, held to its step's places when read back"
        )]
        let shown = next as f32;
        ((next - self.value).abs() > f64::EPSILON)
            .then(|| Request::number(TARGET, shown, call(next, self.decimals), Timing::AfterTaps))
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

/// `bounds` narrowed to the nearest values on `decimals` places inside them, so a target never leaves the range
/// the device reports. A minimum of 44.6 °F with a step of 1 °F becomes 45: clamped to 44.6, a target would go out
/// as 45 and leave − enabled, and a maximum of 89.6 would send 90.
pub(super) fn inward(bounds: Bounds, decimals: u32) -> Bounds {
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

/// The target one `delta` away from `from`, on `decimals` places and within `bounds`;
/// a missing bound does not limit it, and of two crossed bounds the minimum wins.
pub(super) fn stepped(from: f64, delta: f64, bounds: Bounds, decimals: u32) -> f64 {
    let mut target = rounded(from + delta, decimals);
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
        let crossed = inward(
            Bounds {
                min: Some(44.6),
                max: Some(44.9),
            },
            0,
        );
        assert_eq!(
            crossed,
            Bounds {
                min: Some(45.0),
                max: Some(44.0)
            }
        );
        assert_eq!(stepped(44.7, 1.0, crossed, 0), 45.0);
    }
}
