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

//! The press and hold feedback a control shows, sampled each frame.
//!
//! The caller owns these values and draws every frame from them;
//! the renderer is never handed an animation.
//! Time is the caller's monotonic clock, as a `Duration` since any fixed point:
//! each value keeps when it started and is sampled at the `now` the caller passes,
//! so a frame arriving late after an idle stretch draws only the time that really passed.
//! Each value says whether it still moves, so the caller knows to ask for another frame.

mod hold;
mod ripple;
mod shake;

use std::time::Duration;

pub use hold::{Hold, HoldLength, HoldSample};
pub use ripple::{Ripple, RippleSample};
pub use shake::{Shake, ShakeSample};

/// How far an animation `duration` long, started at `since`, has got by `now`, from 0 to 1.
fn progress(since: Duration, now: Duration, duration: Duration) -> f32 {
    now.saturating_sub(since)
        .div_duration_f32(duration)
        .min(1.0)
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}
