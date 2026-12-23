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

use std::time::{Duration, Instant};

use bmc_forge_ui::motion::{Ripple, RippleSample};
use bmc_system_overlay::TouchInput;

use crate::ui::settings::Category;
use crate::{alarms, ui};

/// The controls that answer a press with a ripple.
pub(crate) fn ripples(key: &str) -> bool {
    matches!(
        key,
        ui::settings::BACK_KEY
            | ui::settings::OPEN_KEY
            | ui::CLOSE_KEY
            | ui::settings::RECONFIGURE_KEY
            | ui::settings::system::RESTART_KEY
            | ui::settings::confirm::CONFIRM_KEY
            | ui::settings::confirm::CANCEL_KEY
            | ui::NIGHT_MODE_KEY
            | ui::main_page::ALARMS_KEY
            | ui::main_page::CONTINUE_SETUP_KEY
    ) || Category::from_key(key).is_some()
        || alarms::Alarms::ripples(key)
        || crate::scenes::Scenes::ripples(key)
}

/// The fixed point the library's motion values count their time from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MotionClock {
    epoch: Instant,
}

impl MotionClock {
    pub(crate) fn new(epoch: Instant) -> Self {
        Self { epoch }
    }

    /// `now` as the motion values take it.
    pub(crate) fn at(self, now: Instant) -> Duration {
        now.saturating_duration_since(self.epoch)
    }
}

/// The press under the finger, or fading after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Press {
    pub(crate) key: String,
    pub(crate) ripple: Ripple,
}

impl Press {
    /// Follow the touches resolved for the next frame:
    /// a press on another control starts its own ripple,
    /// and the finger leaving lifts or slides off the one under way.
    pub(crate) fn track(press: &mut Option<Self>, touches: &TouchInput, now: Duration) {
        let held = touches.held.as_ref();
        if let Some(current) = press.as_mut()
            && held.is_none_or(|(key, _)| *key != current.key)
        {
            if touches.click(&current.key).is_some() {
                current.ripple.lift(now);
            } else {
                current.ripple.slide_off(now);
            }
        }
        let is_current = |key: &str| press.as_ref().is_some_and(|current| current.key == key);
        if let Some((key, hit)) = held.filter(|(key, _)| ripples(key) && !is_current(key)) {
            *press = Some(Self {
                key: key.clone(),
                ripple: Ripple::from_hit(*hit, now),
            });
        } else if let Some((key, hit)) = touches
            .click
            .as_ref()
            .filter(|(key, _)| held.is_none() && ripples(key) && !is_current(key))
        {
            // A tap whose press and lift resolved together.
            let mut ripple = Ripple::from_hit(*hit, now);
            ripple.lift(now);
            *press = Some(Self {
                key: key.clone(),
                ripple,
            });
        }
    }
}

/// The control under the finger, or just let go, with its ripple as one frame draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct PressedControl {
    pub key: String,
    pub ripple: RippleSample,
}

impl PressedControl {
    /// The ripple to draw on the control `key`, if that is the one pressed.
    pub(crate) fn ripple_on(&self, key: &str) -> Option<RippleSample> {
        (self.key == key).then_some(self.ripple)
    }
}
