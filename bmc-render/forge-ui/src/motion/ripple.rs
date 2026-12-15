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

use std::time::Duration;

use bmc_ui::TouchHit;

use super::{ease_out_cubic, progress};

/// How long the ripple spreads while the finger stays down.
const SPREAD: Duration = Duration::from_millis(700);
/// How long the ripple takes to finish spreading after a lift, fading out over the same time.
const FINISH: Duration = Duration::from_millis(350);
/// How long the ripple fades when the finger slides off, its spread stopped where it is.
const CANCEL_FADE: Duration = Duration::from_millis(150);
/// The share of the reach the ripple starts at, so the touch shows at once.
const START_SPREAD: f32 = 0.08;

/// The press feedback: a circle centred under the finger.
/// Its radius grows with an ease-out cubic from a small start
/// to the distance to the control's farthest corner,
/// where the circle covers the whole control,
/// and stays there while the finger stays down.
/// A lift finishes the spread quickly as the circle fades out;
/// sliding off freezes the radius and fades it out faster still.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ripple {
    x: f32,
    y: f32,
    reach: f32,
    phase: Phase,
    /// When the current phase began.
    since: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Spreading,
    Finishing { from: f32 },
    Fading { spread: f32 },
}

/// A ripple as one frame draws it, in the pressed control's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RippleSample {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub opacity: f32,
}

impl Ripple {
    /// Creates a ripple spreading from where `hit` came down on a control at `now`.
    /// Each press makes a new one, so a second press spreads from the start again.
    #[must_use]
    pub fn from_hit(hit: TouchHit, now: Duration) -> Self {
        // The distance from the finger to the farthest of the four corners.
        let reach = [
            (0.0, 0.0),
            (hit.width, 0.0),
            (0.0, hit.height),
            (hit.width, hit.height),
        ]
        .into_iter()
        .map(|(x, y): (f32, f32)| (x - hit.x).hypot(y - hit.y))
        .fold(0.0, f32::max);
        Self {
            x: hit.x,
            y: hit.y,
            reach,
            phase: Phase::Spreading,
            since: now,
        }
    }

    /// The finger lifted on the control at `now`: the spread finishes as it fades.
    pub fn lift(&mut self, now: Duration) {
        if self.phase == Phase::Spreading {
            self.phase = Phase::Finishing {
                from: self.spread(now),
            };
            self.since = now;
        }
    }

    /// The finger slid off at `now`, before lifting: the spread stops and fades.
    pub fn slide_off(&mut self, now: Duration) {
        if self.phase == Phase::Spreading {
            self.phase = Phase::Fading {
                spread: self.spread(now),
            };
            self.since = now;
        }
    }

    /// The ripple to draw at `now`; `None` once it has faded.
    #[must_use]
    pub fn sample(&self, now: Duration) -> Option<RippleSample> {
        let opacity = match self.phase {
            Phase::Spreading => 1.0,
            Phase::Finishing { .. } => 1.0 - progress(self.since, now, FINISH),
            Phase::Fading { .. } => 1.0 - progress(self.since, now, CANCEL_FADE),
        };
        (opacity > 0.0).then(|| RippleSample {
            x: self.x,
            y: self.y,
            radius: self.reach * self.spread(now),
            opacity,
        })
    }

    /// Whether a frame later than `now` would draw it differently.
    #[must_use]
    pub fn moving(&self, now: Duration) -> bool {
        let duration = match self.phase {
            Phase::Spreading => SPREAD,
            Phase::Finishing { .. } => FINISH,
            Phase::Fading { .. } => CANCEL_FADE,
        };
        now.saturating_sub(self.since) < duration
    }

    /// How far towards the farthest corner it has spread by `now`, from 0 to 1.
    fn spread(&self, now: Duration) -> f32 {
        match self.phase {
            Phase::Spreading => {
                let t = ease_out_cubic(progress(self.since, now, SPREAD));
                START_SPREAD + (1.0 - START_SPREAD) * t
            }
            Phase::Finishing { from } => {
                let t = ease_out_cubic(progress(self.since, now, FINISH));
                from + (1.0 - from) * t
            }
            Phase::Fading { spread } => spread,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bmc_ui::TouchHit;

    use super::{CANCEL_FADE, FINISH, Ripple, SPREAD, START_SPREAD};

    const EARLY_IN_THE_SPREAD: Duration = Duration::from_millis(175);
    const MID_FINISH: Duration = Duration::from_millis(175);
    const MID_FADE: Duration = Duration::from_millis(75);
    /// When the finger came down: far from zero, so a sample that ignores the start shows.
    const DOWN: Duration = Duration::from_secs(3_600);
    /// A 400 × 104 tile pressed at its top-left corner, so the reach is its diagonal.
    const HIT: TouchHit = TouchHit {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 104.0,
    };

    fn reach() -> f32 {
        HIT.width.hypot(HIT.height)
    }

    fn pressed() -> Ripple {
        Ripple::from_hit(HIT, DOWN)
    }

    fn radius(ripple: &Ripple, now: Duration) -> f32 {
        ripple
            .sample(now)
            .expect("BUG: the ripple still shows")
            .radius
    }

    #[test]
    fn a_press_shows_at_once() {
        assert_eq!(radius(&pressed(), DOWN), START_SPREAD * reach());
    }

    #[test]
    fn a_held_press_reaches_the_farthest_corner_and_stops_moving() {
        let ripple = pressed();
        assert_eq!(radius(&ripple, DOWN + SPREAD), reach());
        assert!(
            !ripple.moving(DOWN + SPREAD),
            "nothing changes while the finger rests"
        );
    }

    #[test]
    fn a_lift_mid_spread_keeps_spreading_from_where_it_was() {
        let mut ripple = pressed();
        let lifted = DOWN + EARLY_IN_THE_SPREAD;
        let at_lift = radius(&ripple, lifted);
        ripple.lift(lifted);
        assert!(
            (radius(&ripple, lifted) - at_lift).abs() < f32::EPSILON,
            "a lift picks the spread up where it was"
        );
        assert!(
            radius(&ripple, lifted + MID_FINISH) > at_lift,
            "and it goes on spreading"
        );
    }

    #[test]
    fn a_lift_mid_spread_ends() {
        let mut ripple = pressed();
        let lifted = DOWN + EARLY_IN_THE_SPREAD;
        ripple.lift(lifted);
        assert_eq!(ripple.sample(lifted + FINISH), None);
        assert!(!ripple.moving(lifted + FINISH));
    }

    #[test]
    fn a_slide_off_stops_the_spread_where_it_is() {
        let mut ripple = pressed();
        let slid = DOWN + EARLY_IN_THE_SPREAD;
        let at_slide = radius(&ripple, slid);
        ripple.slide_off(slid);
        assert_eq!(radius(&ripple, slid + MID_FADE), at_slide);
    }

    #[test]
    fn a_slide_off_fades_out_and_ends() {
        let mut ripple = pressed();
        ripple.slide_off(DOWN);
        assert_eq!(ripple.sample(DOWN + CANCEL_FADE), None);
        assert!(!ripple.moving(DOWN + CANCEL_FADE));
    }

    #[test]
    fn a_lift_after_a_slide_off_changes_nothing() {
        let mut ripple = pressed();
        ripple.slide_off(DOWN);
        let slid = ripple;
        ripple.lift(DOWN + MID_FADE);
        assert_eq!(ripple, slid);
    }
}
