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

//! How often widgets get frame callbacks, read once from `BMC_FRAME_PACING`.

use std::time::Duration;

use bmc_widget_protocol::BMC_FRAME_PACING_ENV;
pub use bmc_widget_protocol::FramePacing;

/// The least time between two callbacks to one widget at half rate,
/// about every second vblank of the 63 Hz panel: a ceiling near 30 Hz, not a target,
/// since widgets render at their own content rate (flip-clock peaks at about 12 Hz).
/// 32 ms rather than 1/30 s locks the cap to every other vblank,
/// so submissions land on a flip instead of drifting across frames.
const HALF_RATE_CALLBACK_INTERVAL: Duration = Duration::from_millis(32);

/// An unknown value falls back to half with a warning.
#[must_use]
pub fn pacing_from_env() -> FramePacing {
    let value = std::env::var(BMC_FRAME_PACING_ENV).ok();
    FramePacing::parse(value.as_deref()).unwrap_or_else(|value| {
        tracing::warn!("{BMC_FRAME_PACING_ENV}={value:?} is neither half nor panel; using half");
        FramePacing::default()
    })
}

/// The least time between two callbacks to one widget.
/// `Panel` needs none: a flip comes at most once a vblank.
#[must_use]
pub fn callback_min_interval(pacing: FramePacing) -> Option<Duration> {
    match pacing {
        FramePacing::Half => Some(HALF_RATE_CALLBACK_INTERVAL),
        FramePacing::Panel => None,
    }
}
