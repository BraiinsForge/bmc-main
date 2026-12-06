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

use bmc_ui::TouchHit;

use super::{ease_out_cubic, progress};

/// How long the ripple spreads while the finger stays down.
const SPREAD_MS: u32 = 700;
/// How long the ripple takes to finish spreading after a lift, fading out over the same time.
const FINISH_MS: u32 = 350;
/// How long the ripple fades when the finger slides off, its spread stopped where it is.
const CANCEL_FADE_MS: u32 = 150;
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
    elapsed_ms: u32,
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
    /// Creates a ripple spreading from where `hit` came down on a control.
    /// Each press makes a new one, so a second press spreads from the start again.
    #[must_use]
    pub fn from_hit(hit: TouchHit) -> Self {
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
            elapsed_ms: 0,
        }
    }

    /// The finger lifted on the control: the spread finishes as it fades.
    pub fn lift(&mut self) {
        if self.phase == Phase::Spreading {
            self.phase = Phase::Finishing {
                from: self.spread(),
            };
            self.elapsed_ms = 0;
        }
    }

    /// The finger slid off before lifting: the spread stops and fades.
    pub fn slide_off(&mut self) {
        if self.phase == Phase::Spreading {
            self.phase = Phase::Fading {
                spread: self.spread(),
            };
            self.elapsed_ms = 0;
        }
    }

    pub fn advance(&mut self, delta_ms: u32) {
        self.elapsed_ms = self.elapsed_ms.saturating_add(delta_ms);
    }

    /// The ripple to draw this frame; `None` once it has faded.
    #[must_use]
    pub fn sample(&self) -> Option<RippleSample> {
        let opacity = match self.phase {
            Phase::Spreading => 1.0,
            Phase::Finishing { .. } => 1.0 - progress(self.elapsed_ms, FINISH_MS),
            Phase::Fading { .. } => 1.0 - progress(self.elapsed_ms, CANCEL_FADE_MS),
        };
        (opacity > 0.0).then(|| RippleSample {
            x: self.x,
            y: self.y,
            radius: self.reach * self.spread(),
            opacity,
        })
    }

    /// Whether a later frame would draw it differently.
    #[must_use]
    pub fn moving(&self) -> bool {
        let duration_ms = match self.phase {
            Phase::Spreading => SPREAD_MS,
            Phase::Finishing { .. } => FINISH_MS,
            Phase::Fading { .. } => CANCEL_FADE_MS,
        };
        self.elapsed_ms < duration_ms
    }

    /// How far towards the farthest corner it has spread, from 0 to 1.
    fn spread(&self) -> f32 {
        match self.phase {
            Phase::Spreading => {
                let t = ease_out_cubic(progress(self.elapsed_ms, SPREAD_MS));
                START_SPREAD + (1.0 - START_SPREAD) * t
            }
            Phase::Finishing { from } => {
                let t = ease_out_cubic(progress(self.elapsed_ms, FINISH_MS));
                from + (1.0 - from) * t
            }
            Phase::Fading { spread } => spread,
        }
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::TouchHit;

    use super::{CANCEL_FADE_MS, FINISH_MS, Ripple, SPREAD_MS, START_SPREAD};

    const EARLY_IN_THE_SPREAD_MS: u32 = 175;
    const MID_FINISH_MS: u32 = 175;
    const MID_FADE_MS: u32 = 75;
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

    fn radius(ripple: &Ripple) -> f32 {
        ripple.sample().expect("BUG: the ripple still shows").radius
    }

    #[test]
    fn a_press_shows_at_once() {
        assert_eq!(radius(&Ripple::from_hit(HIT)), START_SPREAD * reach());
    }

    #[test]
    fn a_held_press_reaches_the_farthest_corner_and_stops_moving() {
        let mut ripple = Ripple::from_hit(HIT);
        ripple.advance(SPREAD_MS);
        assert_eq!(radius(&ripple), reach());
        assert!(!ripple.moving(), "nothing changes while the finger rests");
    }

    #[test]
    fn a_lift_mid_spread_keeps_spreading_from_where_it_was() {
        let mut ripple = Ripple::from_hit(HIT);
        ripple.advance(EARLY_IN_THE_SPREAD_MS);
        let at_lift = radius(&ripple);
        ripple.lift();
        assert!(
            (radius(&ripple) - at_lift).abs() < f32::EPSILON,
            "a lift picks the spread up where it was"
        );
        ripple.advance(MID_FINISH_MS);
        assert!(radius(&ripple) > at_lift, "and it goes on spreading");
    }

    #[test]
    fn a_lift_mid_spread_ends() {
        let mut ripple = Ripple::from_hit(HIT);
        ripple.advance(EARLY_IN_THE_SPREAD_MS);
        ripple.lift();
        ripple.advance(FINISH_MS);
        assert_eq!(ripple.sample(), None);
        assert!(!ripple.moving());
    }

    #[test]
    fn a_slide_off_stops_the_spread_where_it_is() {
        let mut ripple = Ripple::from_hit(HIT);
        ripple.advance(EARLY_IN_THE_SPREAD_MS);
        let at_slide = radius(&ripple);
        ripple.slide_off();
        ripple.advance(MID_FADE_MS);
        assert_eq!(radius(&ripple), at_slide);
    }

    #[test]
    fn a_slide_off_fades_out_and_ends() {
        let mut ripple = Ripple::from_hit(HIT);
        ripple.slide_off();
        ripple.advance(CANCEL_FADE_MS);
        assert_eq!(ripple.sample(), None);
        assert!(!ripple.moving());
    }

    #[test]
    fn a_lift_after_a_slide_off_changes_nothing() {
        let mut ripple = Ripple::from_hit(HIT);
        ripple.slide_off();
        let slid = ripple;
        ripple.lift();
        assert_eq!(ripple, slid);
    }
}
