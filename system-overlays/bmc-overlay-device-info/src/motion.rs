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

//! The ripple under a finger on the settings step's buttons.

// TODO(BDK-1269): share `Press` with the settings tray's copy.

use std::time::{Duration, Instant};

use bmc_forge_ui::RippleSample;
use bmc_forge_ui::motion::Ripple;
use bmc_render::tree::TouchHit;
use bmc_system_overlay::TouchInput;

use crate::ui::SkipKey;

fn ripples(key: &str) -> bool {
    SkipKey::parse(key).is_some_and(|control| control != SkipKey::Outside)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Finger {
    Down,
    Up,
}

/// The press under the finger, or fading after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Press {
    pub(crate) key: String,
    /// Where the ripple's clock starts.
    origin: Instant,
    finger: Finger,
    ripple: Ripple,
}

impl Press {
    fn new(key: &str, hit: TouchHit, origin: Instant) -> Self {
        Self {
            key: key.to_owned(),
            origin,
            finger: Finger::Down,
            ripple: Ripple::from_hit(hit, Duration::ZERO),
        }
    }

    fn clock(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.origin)
    }

    pub(crate) fn sample(&self, now: Instant) -> Option<RippleSample> {
        self.ripple.sample(self.clock(now))
    }

    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.ripple.moving(self.clock(now))
    }

    /// Follow the touches resolved for the frame at `now`:
    /// each new press starts its own ripple,
    /// the finger leaving lifts or slides off the one under way,
    /// and a faded one is let go.
    pub(crate) fn track(press: &mut Option<Self>, touches: &TouchInput, now: Instant) {
        let held = touches.held.as_ref();
        let is_pressing = |key: &str| {
            press
                .as_ref()
                .is_some_and(|current| current.finger == Finger::Down && current.key == key)
        };
        let new_hold = held.filter(|(key, _)| ripples(key) && !is_pressing(key));
        let new_tap = touches
            .click
            .as_ref()
            .filter(|(key, _)| held.is_none() && ripples(key) && !is_pressing(key));
        if let Some(current) = press.as_mut()
            && current.finger == Finger::Down
            && held.is_none_or(|(key, _)| *key != current.key)
        {
            let at = current.clock(now);
            if touches.click(&current.key).is_some() {
                current.ripple.lift(at);
            } else {
                current.ripple.slide_off(at);
            }
            current.finger = Finger::Up;
        }
        if let Some((key, hit)) = new_hold {
            *press = Some(Self::new(key, *hit, now));
        } else if let Some((key, hit)) = new_tap {
            // A tap whose press and lift resolved together.
            let mut tap = Self::new(key, *hit, now);
            tap.ripple.lift(Duration::ZERO);
            tap.finger = Finger::Up;
            *press = Some(tap);
        }
        if press
            .as_ref()
            .is_some_and(|current| current.sample(now).is_none())
        {
            *press = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use bmc_render::tree::TouchHit;
    use bmc_system_overlay::TouchInput;

    use super::Press;
    use crate::ui::SkipKey;

    const HIT: TouchHit = TouchHit {
        x: 20.0,
        y: 10.0,
        width: 120.0,
        height: 40.0,
    };
    const FRAME: Duration = Duration::from_millis(16);

    fn touches(held: Option<SkipKey>, click: Option<SkipKey>) -> TouchInput {
        TouchInput {
            held: held.map(|key| (key.key().to_owned(), HIT)),
            click: click.map(|key| (key.key().to_owned(), HIT)),
            strokes: Vec::new(),
            arrived: true,
        }
    }

    #[test]
    fn a_press_on_continue_ripples_until_it_fades_after_the_lift() {
        let t0 = Instant::now();
        let mut press = None;
        Press::track(&mut press, &touches(Some(SkipKey::Confirm), None), t0);
        assert!(
            press.as_ref().is_some_and(|press| press.moving(t0)),
            "the ripple spreads under the finger"
        );
        Press::track(
            &mut press,
            &touches(None, Some(SkipKey::Confirm)),
            t0 + FRAME,
        );
        let faded = t0 + FRAME + Duration::from_secs(1);
        Press::track(&mut press, &TouchInput::default(), faded);
        assert_eq!(press, None, "a faded ripple stops asking for frames");
    }

    #[test]
    fn a_second_press_while_the_first_fades_spreads_anew() {
        let t0 = Instant::now();
        let mut press = None;
        Press::track(&mut press, &touches(Some(SkipKey::Confirm), None), t0);
        Press::track(
            &mut press,
            &touches(None, Some(SkipKey::Confirm)),
            t0 + FRAME,
        );
        let again = t0 + FRAME * 2;
        Press::track(&mut press, &touches(Some(SkipKey::Confirm), None), again);
        let sample = press
            .and_then(|press| press.sample(again))
            .expect("BUG: a press under the finger draws a ripple");
        assert!(
            (sample.opacity - 1.0).abs() < f32::EPSILON,
            "the retry spreads at full strength instead of fading with the first"
        );
    }

    #[test]
    fn a_tap_resolved_at_once_still_ripples() {
        let now = Instant::now();
        let mut press = None;
        Press::track(&mut press, &touches(None, Some(SkipKey::Open)), now);
        assert!(press.is_some_and(|press| press.sample(now).is_some()));
    }

    #[test]
    fn a_tap_beside_the_dialog_draws_no_ripple() {
        let mut press = None;
        Press::track(
            &mut press,
            &touches(Some(SkipKey::Outside), None),
            Instant::now(),
        );
        assert_eq!(press, None, "the scrim is no button");
    }
}
