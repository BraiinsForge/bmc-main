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

//! Critically damped spring that carries the scene strip to rest.
//!
//! `x(t) = (A + B·t)·e^(−ωt)`, with `A` the start displacement from the target
//! and `B = v₀ + ω·A`.
//! While `v₀` points toward the target and stays within `ω·|A|`,
//! `A + B·t` keeps its sign, so the strip only closes in and never overshoots.

use std::time::Duration;

/// Distance from the target under which the strip counts as landed.
/// Closer in, the strip already looks still, and the tail would only delay the landing.
const REST_DISTANCE_PX: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SettleSpring {
    /// `A`, px from the target at the start.
    displacement: f64,
    /// `B`, px/s.
    b: f64,
    /// `ω`, 1/s.
    omega: f64,
}

impl SettleSpring {
    /// A spring of angular frequency `omega`, in 1/s, starting `displacement` px from its target
    /// with the finger moving at `velocity` px/s, both signed like a strip offset.
    ///
    /// Only the finger's speed toward the target carries over, capped at `ω·|A|`:
    /// a finger moving away starts the strip from rest,
    /// and a faster flick would pass the target once.
    /// So no release lands later than the same distance from rest.
    pub(crate) fn new(displacement: f64, velocity: f64, omega: f64) -> Self {
        let toward_target = displacement.signum();
        let speed_toward = (-velocity * toward_target)
            .max(0.0)
            .min(omega * displacement.abs());
        let start_velocity = -toward_target * speed_toward;
        Self {
            displacement,
            b: start_velocity + omega * displacement,
            omega,
        }
    }

    /// The displacement drawn after `elapsed`, in whole px, and 0 from the landing on.
    pub(crate) fn offset_at(&self, elapsed: Duration) -> i32 {
        if self.landed(elapsed) {
            return 0;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the displacement never exceeds the panel-sized start"
        )]
        let offset = self.displacement_at(elapsed).round() as i32;
        offset
    }

    /// Whether the strip is within [`REST_DISTANCE_PX`] of its target after `elapsed`.
    pub(crate) fn landed(&self, elapsed: Duration) -> bool {
        self.displacement_at(elapsed).abs() < REST_DISTANCE_PX
    }

    /// The first whole millisecond the spring counts as landed.
    #[cfg(test)]
    pub(crate) fn landing_time(&self) -> Duration {
        (0..10_000)
            .map(Duration::from_millis)
            .find(|&elapsed| self.landed(elapsed))
            .expect("BUG: a panel-sized settle lands well within 10 s")
    }

    fn displacement_at(&self, elapsed: Duration) -> f64 {
        let t = elapsed.as_secs_f64();
        (self.displacement + self.b * t) * (-self.omega * t).exp()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::SettleSpring;

    /// The properties below hold for any angular frequency.
    const OMEGA: f64 = 36.0;

    fn start_velocity(spring: &SettleSpring) -> f64 {
        let step = Duration::from_micros(10);
        (spring.displacement_at(step) - spring.displacement_at(Duration::ZERO)) / step.as_secs_f64()
    }

    fn assert_only_closes_in(displacement: f64, velocity: f64) {
        let spring = SettleSpring::new(displacement, velocity, OMEGA);
        let landed_ms = u64::try_from(spring.landing_time().as_millis())
            .expect("BUG: landing_time searches 10 s at most");
        let mut previous = spring.displacement_at(Duration::ZERO);
        for ms in 1..=landed_ms {
            let current = spring.displacement_at(Duration::from_millis(ms));
            assert!(
                current.abs() <= previous.abs(),
                "from {displacement} at {velocity} px/s: moved away at {ms} ms \
                 ({previous} -> {current})"
            );
            assert!(
                current * displacement >= 0.0,
                "from {displacement} at {velocity} px/s: crossed the target at {ms} ms"
            );
            previous = current;
        }
    }

    #[test]
    fn leaves_at_the_release_offset_and_the_finger_speed() {
        let spring = SettleSpring::new(300.0, -1500.0, OMEGA);

        assert_eq!(spring.offset_at(Duration::ZERO), 300);
        let velocity = start_velocity(&spring);
        assert!((velocity + 1500.0).abs() <= 20.0, "left at {velocity} px/s");
    }

    #[test]
    fn from_rest_only_closes_in() {
        assert_only_closes_in(400.0, 0.0);
        assert_only_closes_in(-400.0, 0.0);
    }

    #[test]
    fn a_flick_toward_the_target_only_closes_in() {
        assert_only_closes_in(50.0, -20_000.0);
        assert_only_closes_in(-50.0, 20_000.0);
    }

    #[test]
    fn a_finger_moving_away_only_closes_in() {
        assert_only_closes_in(50.0, 3000.0);
        assert_only_closes_in(-50.0, -3000.0);
    }

    #[test]
    fn a_capped_flick_leaves_at_the_cap() {
        let spring = SettleSpring::new(50.0, -20_000.0, OMEGA);

        let velocity = start_velocity(&spring);
        let cap = OMEGA * 50.0;
        assert!((velocity + cap).abs() <= 20.0, "left at {velocity} px/s");
    }

    #[test]
    fn a_finger_moving_away_leaves_from_rest() {
        let spring = SettleSpring::new(50.0, 3000.0, OMEGA);

        let velocity = start_velocity(&spring);
        assert!(velocity.abs() <= 20.0, "left at {velocity} px/s");
    }

    #[test]
    fn draws_zero_from_the_landing_on() {
        let spring = SettleSpring::new(-400.0, 1200.0, OMEGA);
        let landed = spring.landing_time();

        assert_ne!(
            spring.offset_at(landed.saturating_sub(Duration::from_millis(1))),
            0
        );
        for ms in 0..=5000 {
            assert_eq!(spring.offset_at(landed + Duration::from_millis(ms)), 0);
        }
    }

    #[test]
    fn an_absurd_flick_lands_no_later_than_from_rest() {
        let flicked = SettleSpring::new(1000.0, -1.0e9, OMEGA);
        let still = SettleSpring::new(1000.0, 0.0, OMEGA);

        assert!(flicked.landing_time() <= still.landing_time());
    }

    #[test]
    fn a_faster_release_carries_the_strip_further() {
        let still = SettleSpring::new(300.0, 0.0, OMEGA);
        let flicked = SettleSpring::new(300.0, -3000.0, OMEGA);

        let at = Duration::from_millis(50);
        assert!(flicked.displacement_at(at) < still.displacement_at(at));
    }

    #[test]
    fn no_displacement_stays_at_rest() {
        let spring = SettleSpring::new(0.0, -800.0, OMEGA);

        assert!(spring.landed(Duration::ZERO));
        for ms in 0..=500 {
            assert_eq!(
                spring.offset_at(Duration::from_millis(ms)),
                0,
                "a finger's speed alone must not move a strip already at rest, {ms} ms in"
            );
        }
    }
}
