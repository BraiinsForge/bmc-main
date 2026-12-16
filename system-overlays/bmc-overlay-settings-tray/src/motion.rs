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

use bmc_forge_ui::motion::{Hold, HoldLength, Ripple, RippleSample, Shake};
use bmc_forge_ui::toggle_tile::TileFeedback;
use bmc_system_overlay::TouchInput;

use crate::ui::settings::Category;
use crate::{alarms, fsm, ui};

/// The controls that answer a press with a ripple.
pub(crate) fn ripples(key: &str) -> bool {
    matches!(
        key,
        ui::settings::BACK_KEY
            | ui::settings::OPEN_KEY
            | ui::CLOSE_KEY
            | ui::WIFI_RECONFIG_KEY
            | ui::NIGHT_MODE_KEY
            | ui::main_page::ALARMS_KEY
            | ui::RESTART_KEY
    ) || Category::from_key(key).is_some()
        || alarms::Alarms::ripples(key)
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
    /// Follow the touches resolved for the next frame, returning the key of a press that started:
    /// a press on another control starts its own ripple,
    /// and the finger leaving lifts or slides off the one under way.
    pub(crate) fn track(
        press: &mut Option<Self>,
        touches: &TouchInput,
        now: Duration,
    ) -> Option<String> {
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
            Some(key.clone())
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
            Some(key.clone())
        } else {
            None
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

/// A hold-to-act row's feedback: the ring drawn alongside its state machine, which decides,
/// and the row's shake after a hold let go early or a press it refused.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct HoldMotion {
    pub(crate) hold: Option<Hold>,
    pub(crate) shake: Option<Shake>,
}

impl HoldMotion {
    pub(crate) fn start(&mut self, length: HoldLength, now: Duration) {
        self.hold = Some(Hold::new(length, now));
        self.shake = None;
    }

    /// The state machine went back to rest: a ring let go early drains and shakes the row.
    pub(crate) fn release(&mut self, now: Duration) {
        if self.hold.as_mut().is_some_and(|hold| hold.release(now)) {
            self.refuse(now);
        }
    }

    /// The row says no.
    pub(crate) fn refuse(&mut self, now: Duration) {
        self.shake = Some(Shake::new(now));
    }

    /// Lets go of the ring and the shake once each stands still at `now`.
    pub(crate) fn settle(&mut self, now: Duration) {
        if let Some(hold) = self.hold.as_mut() {
            // The state machine acts; polling only lets a full ring stand, then go.
            let _ = hold.poll(now);
        }
        self.hold = self.hold.filter(|hold| hold.moving(now));
        self.shake = self.shake.filter(|shake| shake.moving(now));
    }

    pub(crate) fn moving(&self, now: Duration) -> bool {
        self.hold.is_some_and(|hold| hold.moving(now))
            || self.shake.is_some_and(|shake| shake.moving(now))
    }

    /// The ring and the shake at `now`; the press is sampled on its own.
    pub(crate) fn feedback(&self, now: Duration) -> TileFeedback {
        TileFeedback {
            ripple: None,
            shake: self.shake.map(|shake| shake.sample(now)),
            hold: self.hold.map(|hold| hold.sample(now)),
        }
    }
}

pub(crate) const WIFI_HOLD_LENGTH: HoldLength =
    HoldLength::from_total(fsm::WIFI_HOLD).expect("BUG: the Wi-Fi hold outlasts the ring's delay");
pub(crate) const RESTART_HOLD_LENGTH: HoldLength = HoldLength::from_total(fsm::RESTART_HOLD)
    .expect("BUG: the restart hold outlasts the ring's delay");

/// The whole seconds a `hold` begun at `since` has left at `now`, as a hint counts them down.
pub(crate) fn seconds_left(hold: Duration, since: Instant, now: Instant) -> u64 {
    hold.saturating_sub(now.saturating_duration_since(since))
        .as_millis()
        .div_ceil(1_000)
        .try_into()
        .unwrap_or(u64::MAX)
}
