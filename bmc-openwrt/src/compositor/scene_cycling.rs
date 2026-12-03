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

//! Automatic scene cycling state machine.

use bmc::compositor::SceneCyclingTransition;
use std::time::{Duration, Instant};

use super::settle_spring::SettleSpring;

pub(crate) const PRE_TRANSITION_DURATION: Duration = Duration::from_millis(100);
const FADE_DURATION: Duration = Duration::from_millis(300);
/// Angular frequency of the slide's spring, in 1/s.
/// Gentler than a swipe's settle: a Deck-wide slide lands in about 550 ms.
const SLIDE_OMEGA: f64 = 16.0;
/// Frame tick of the animations the compositor drives.
pub(crate) const ANIMATION_TICK: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SceneCyclingRuntimeConfig {
    pub(crate) enabled: bool,
    pub(crate) default_duration: Duration,
    pub(crate) transition: SceneCyclingTransition,
}

impl Default for SceneCyclingRuntimeConfig {
    fn default() -> Self {
        Self::from(bmc::compositor::SceneCycling::default())
    }
}

impl From<bmc::compositor::SceneCycling> for SceneCyclingRuntimeConfig {
    fn from(config: bmc::compositor::SceneCycling) -> Self {
        Self {
            enabled: config.automatic_cycling_enabled,
            default_duration: config.automatic_cycling_default_duration,
            transition: config.transition,
        }
    }
}

/// Per-frame animation value of an in-flight automatic transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TransitionFrame {
    /// How far the incoming scene still is from its resting place, `logical_width` down to `0`;
    /// the outgoing scene leads it by a screen width, less the seam overlap.
    Slide { to_rest: i32 },
    /// Cross-fade progress, `0.0` to `1.0`: the incoming scene's opacity,
    /// with the outgoing scene at the complement.
    Fade { progress: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AutomaticCyclingPhase {
    PausedDisabled {
        started_at: Instant,
    },
    WaitingForTimer {
        started_at: Instant,
    },
    PreTransition {
        started_at: Instant,
    },
    Transition {
        started_at: Instant,
        motion: TransitionMotion,
    },
}

/// A configured transition that moves on screen; a cut finishes straight from the pre-transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnimatedTransition {
    Slide,
    Fade,
}

/// How a transition animates, fixed when it starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TransitionMotion {
    /// The incoming scene glides into place on the settle spring, from rest.
    Slide(SettleSpring),
    Fade,
}

impl TransitionMotion {
    fn new(transition: AnimatedTransition, logical_width: u32) -> Self {
        match transition {
            AnimatedTransition::Slide => Self::Slide(SettleSpring::new(
                f64::from(logical_width),
                0.0,
                SLIDE_OMEGA,
            )),
            AnimatedTransition::Fade => Self::Fade,
        }
    }

    fn finished(self, elapsed: Duration) -> bool {
        match self {
            Self::Slide(spring) => spring.landed(elapsed),
            Self::Fade => elapsed >= FADE_DURATION,
        }
    }

    fn frame(self, elapsed: Duration) -> TransitionFrame {
        match self {
            Self::Slide(spring) => TransitionFrame::Slide {
                to_rest: spring.offset_at(elapsed),
            },
            Self::Fade => TransitionFrame::Fade {
                progress: (elapsed.as_secs_f32() / FADE_DURATION.as_secs_f32()).min(1.0),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutomaticCyclingAction {
    None,
    BeginPreTransition,
    BeginTransition(AnimatedTransition),
    FinishTransition,
}

#[derive(Debug, Clone)]
pub(crate) struct AutomaticCycling {
    config: SceneCyclingRuntimeConfig,
    pending_config: Option<SceneCyclingRuntimeConfig>,
    phase: AutomaticCyclingPhase,
    /// Night-mode gate, separate from the user's `config.enabled`: cycling stops
    /// for the whole of night mode, so the cycler cannot walk away from the scene
    /// the panel will wake on. Unlike a config disable this takes effect at once,
    /// and night mode can start while the panel is still lit — so the caller has
    /// to undo a slide that is already running.
    suspended: bool,
    /// An opaque layer covers the output. Kept apart from `suspended`,
    /// which the night-mode watch re-sends and would otherwise lift.
    covered: bool,
}

impl AutomaticCycling {
    pub(crate) fn new(started_at: Instant, config: SceneCyclingRuntimeConfig) -> Self {
        Self {
            config,
            pending_config: None,
            phase: AutomaticCyclingPhase::PausedDisabled { started_at },
            suspended: false,
            covered: false,
        }
    }

    pub(crate) fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
    }

    pub(crate) fn set_covered(&mut self, covered: bool) {
        self.covered = covered;
    }

    pub(crate) fn phase(&self) -> AutomaticCyclingPhase {
        self.phase
    }

    pub(crate) fn default_duration(&self) -> Duration {
        self.config.default_duration
    }

    #[cfg(test)]
    pub(crate) fn transition(&self) -> SceneCyclingTransition {
        self.config.transition
    }

    pub(crate) fn set_config(&mut self, config: SceneCyclingRuntimeConfig) {
        if matches!(
            self.phase,
            AutomaticCyclingPhase::PreTransition { .. } | AutomaticCyclingPhase::Transition { .. }
        ) {
            self.pending_config = Some(config);
            return;
        }
        self.pending_config = None;
        self.config = config;
    }

    pub(crate) fn reevaluate(
        &mut self,
        now: Instant,
        has_cycleable_scenes: bool,
        scene_count: usize,
        touch_active: bool,
    ) {
        if self.suspended
            || self.covered
            || !self.config.enabled
            || !has_cycleable_scenes
            || scene_count < 2
            || touch_active
        {
            self.phase = AutomaticCyclingPhase::PausedDisabled { started_at: now };
            return;
        }

        if matches!(self.phase, AutomaticCyclingPhase::PausedDisabled { .. }) {
            self.phase = AutomaticCyclingPhase::WaitingForTimer { started_at: now };
        }
    }

    pub(crate) fn reset_waiting(&mut self, now: Instant, scene_count: usize, touch_active: bool) {
        if let Some(config) = self.pending_config.take() {
            self.config = config;
        }
        if !self.suspended
            && !self.covered
            && self.config.enabled
            && scene_count >= 2
            && !touch_active
        {
            self.phase = AutomaticCyclingPhase::WaitingForTimer { started_at: now };
        } else {
            self.phase = AutomaticCyclingPhase::PausedDisabled { started_at: now };
        }
    }

    pub(crate) fn enter_pre_transition(&mut self, now: Instant) {
        self.phase = AutomaticCyclingPhase::PreTransition { started_at: now };
    }

    pub(crate) fn enter_transition(
        &mut self,
        now: Instant,
        transition: AnimatedTransition,
        logical_width: u32,
    ) {
        self.phase = AutomaticCyclingPhase::Transition {
            started_at: now,
            motion: TransitionMotion::new(transition, logical_width),
        };
    }

    pub(crate) fn transition_frame(&self, now: Instant) -> Option<TransitionFrame> {
        let AutomaticCyclingPhase::Transition { started_at, motion } = self.phase else {
            return None;
        };
        Some(motion.frame(now.saturating_duration_since(started_at)))
    }

    pub(crate) fn next_delay(&self, now: Instant, active_duration: Duration) -> Option<Duration> {
        match self.phase {
            AutomaticCyclingPhase::PausedDisabled { .. } => None,
            AutomaticCyclingPhase::WaitingForTimer { started_at } => {
                Some(remaining_delay(now, started_at, active_duration))
            }
            AutomaticCyclingPhase::PreTransition { started_at, .. } => {
                Some(remaining_delay(now, started_at, PRE_TRANSITION_DURATION))
            }
            AutomaticCyclingPhase::Transition { .. } => Some(ANIMATION_TICK),
        }
    }

    pub(crate) fn on_timer(
        &mut self,
        now: Instant,
        active_duration: Duration,
    ) -> AutomaticCyclingAction {
        match self.phase {
            AutomaticCyclingPhase::PausedDisabled { .. } => AutomaticCyclingAction::None,
            AutomaticCyclingPhase::WaitingForTimer { started_at } => {
                if now.saturating_duration_since(started_at) >= active_duration {
                    AutomaticCyclingAction::BeginPreTransition
                } else {
                    AutomaticCyclingAction::None
                }
            }
            AutomaticCyclingPhase::PreTransition { started_at, .. } => {
                if now.saturating_duration_since(started_at) >= PRE_TRANSITION_DURATION {
                    match self.config.transition {
                        SceneCyclingTransition::None => AutomaticCyclingAction::FinishTransition,
                        SceneCyclingTransition::Slide => {
                            AutomaticCyclingAction::BeginTransition(AnimatedTransition::Slide)
                        }
                        SceneCyclingTransition::Fade => {
                            AutomaticCyclingAction::BeginTransition(AnimatedTransition::Fade)
                        }
                    }
                } else {
                    AutomaticCyclingAction::None
                }
            }
            AutomaticCyclingPhase::Transition { started_at, motion } => {
                if motion.finished(now.saturating_duration_since(started_at)) {
                    AutomaticCyclingAction::FinishTransition
                } else {
                    AutomaticCyclingAction::None
                }
            }
        }
    }
}

fn remaining_delay(now: Instant, started_at: Instant, duration: Duration) -> Duration {
    duration.saturating_sub(now.saturating_duration_since(started_at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn cycling_config(enabled: bool) -> SceneCyclingRuntimeConfig {
        SceneCyclingRuntimeConfig {
            enabled,
            default_duration: Duration::from_secs(30),
            transition: SceneCyclingTransition::Slide,
        }
    }

    fn cycling_config_with_transition(
        transition: SceneCyclingTransition,
    ) -> SceneCyclingRuntimeConfig {
        SceneCyclingRuntimeConfig {
            transition,
            ..cycling_config(true)
        }
    }

    #[test]
    fn automatic_cycling_disabled_enters_paused_disabled() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(false));

        state.reevaluate(now, true, 2, false);

        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ));
    }

    #[test]
    fn automatic_cycling_enabled_waits_for_timer_with_two_scenes() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));

        state.reevaluate(now, true, 2, false);

        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::WaitingForTimer { .. }
        ));
        assert_eq!(
            state.next_delay(now, Duration::from_secs(30)),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            state.next_delay(now + Duration::from_secs(10), Duration::from_secs(30)),
            Some(Duration::from_secs(20)),
        );
    }

    #[test]
    fn disabling_during_waiting_pauses_immediately() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.reevaluate(now, true, 2, false);

        state.set_config(cycling_config(false));
        state.reevaluate(now, true, 2, false);

        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ));
        assert_eq!(state.next_delay(now, Duration::from_secs(30)), None);
    }

    #[test]
    fn automatic_cycling_advances_from_waiting_to_pre_transition() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));

        state.reevaluate(now, true, 2, false);

        let action = state.on_timer(now + Duration::from_secs(30), Duration::from_secs(30));

        assert_eq!(action, AutomaticCyclingAction::BeginPreTransition);
    }

    #[test]
    fn automatic_cycling_pre_transition_waits_before_slide() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_pre_transition(now);

        assert_eq!(
            state.on_timer(now + PRE_TRANSITION_DURATION, Duration::from_secs(30)),
            AutomaticCyclingAction::BeginTransition(AnimatedTransition::Slide)
        );
    }

    #[test]
    fn a_fade_begins_as_a_fade() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(
            now,
            cycling_config_with_transition(SceneCyclingTransition::Fade),
        );
        state.enter_pre_transition(now);

        assert_eq!(
            state.on_timer(now + PRE_TRANSITION_DURATION, Duration::from_secs(30)),
            AutomaticCyclingAction::BeginTransition(AnimatedTransition::Fade)
        );
    }

    /// When a full-width slide on a 1000 px panel lands.
    fn slide_landing() -> Duration {
        SettleSpring::new(1000.0, 0.0, SLIDE_OMEGA).landing_time()
    }

    fn slide_to_rest(state: &AutomaticCycling, at: Instant) -> i32 {
        match state.transition_frame(at) {
            Some(TransitionFrame::Slide { to_rest }) => to_rest,
            other => panic!("BUG: expected a slide frame, got {other:?}"),
        }
    }

    #[test]
    fn automatic_cycling_slide_finishes_when_the_spring_lands() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_transition(now, AnimatedTransition::Slide, 1000);

        let landing = slide_landing();
        assert!(
            (Duration::from_millis(522)..Duration::from_millis(536)).contains(&landing),
            "a 1000 px slide lands in about 530 ms, not at a fixed duration: {landing:?}"
        );
        assert_eq!(
            state.on_timer(
                now + landing.saturating_sub(Duration::from_millis(1)),
                Duration::from_secs(30)
            ),
            AutomaticCyclingAction::None
        );
        assert_eq!(
            state.on_timer(now + landing, Duration::from_secs(30)),
            AutomaticCyclingAction::FinishTransition
        );
    }

    #[test]
    fn automatic_cycling_fade_finishes_after_its_duration() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(
            now,
            cycling_config_with_transition(SceneCyclingTransition::Fade),
        );
        state.enter_transition(now, AnimatedTransition::Fade, 1000);

        assert_eq!(
            state.on_timer(
                now + FADE_DURATION.saturating_sub(Duration::from_millis(1)),
                Duration::from_secs(30)
            ),
            AutomaticCyclingAction::None
        );
        assert_eq!(
            state.on_timer(now + FADE_DURATION, Duration::from_secs(30)),
            AutomaticCyclingAction::FinishTransition
        );
    }

    #[test]
    fn automatic_cycling_slide_frame_follows_the_spring_from_rest() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_transition(now, AnimatedTransition::Slide, 1000);

        assert_eq!(slide_to_rest(&state, now), 1000);
        let mid_slide = slide_to_rest(&state, now + Duration::from_millis(150));
        assert!(
            (307..=309).contains(&mid_slide),
            "150 ms in, the incoming scene is about 308 px from rest: {mid_slide}"
        );
        assert_eq!(slide_to_rest(&state, now + slide_landing()), 0);
        assert_eq!(slide_to_rest(&state, now + Duration::from_millis(900)), 0);
    }

    #[test]
    fn automatic_cycling_slide_never_moves_back_toward_the_outgoing_scene() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_transition(now, AnimatedTransition::Slide, 1000);

        let mut previous = slide_to_rest(&state, now);
        for ms in 1..=600 {
            let to_rest = slide_to_rest(&state, now + Duration::from_millis(ms));
            assert!(
                to_rest <= previous,
                "moved back at {ms} ms: {previous} -> {to_rest}"
            );
            previous = to_rest;
        }
    }

    #[test]
    fn automatic_cycling_slide_speeds_up_from_rest() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_transition(now, AnimatedTransition::Slide, 1000);

        let tick = Duration::from_millis(16);
        let first_frame = slide_to_rest(&state, now) - slide_to_rest(&state, now + tick);
        let second_frame =
            slide_to_rest(&state, now + tick) - slide_to_rest(&state, now + tick * 2);
        assert!(
            first_frame < second_frame,
            "the slide must not leave at its top speed: {first_frame} px then {second_frame} px"
        );
    }

    #[test]
    fn automatic_cycling_fade_frame_follows_elapsed_progress() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(
            now,
            cycling_config_with_transition(SceneCyclingTransition::Fade),
        );
        state.enter_transition(now, AnimatedTransition::Fade, 1000);

        assert_eq!(
            state.transition_frame(now),
            Some(TransitionFrame::Fade { progress: 0.0 })
        );
        assert_eq!(
            state.transition_frame(now + Duration::from_millis(150)),
            Some(TransitionFrame::Fade { progress: 0.5 }),
        );
        assert_eq!(
            state.transition_frame(now + Duration::from_millis(600)),
            Some(TransitionFrame::Fade { progress: 1.0 }),
        );
    }

    #[test]
    fn no_transition_frame_outside_transition_phase() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(
            now,
            cycling_config_with_transition(SceneCyclingTransition::Fade),
        );
        state.enter_pre_transition(now);

        assert_eq!(state.transition_frame(now), None);
    }

    #[test]
    fn disabling_during_pre_transition_waits_until_next_wait_period() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_pre_transition(now);

        state.set_config(cycling_config(false));
        state.reevaluate(now, true, 2, false);

        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PreTransition { .. }
        ));
        assert_eq!(
            state.on_timer(now + PRE_TRANSITION_DURATION, Duration::from_secs(30)),
            AutomaticCyclingAction::BeginTransition(AnimatedTransition::Slide),
        );

        state.enter_transition(
            now + PRE_TRANSITION_DURATION,
            AnimatedTransition::Slide,
            1000,
        );
        assert_eq!(
            state.on_timer(
                now + PRE_TRANSITION_DURATION + slide_landing(),
                Duration::from_secs(30)
            ),
            AutomaticCyclingAction::FinishTransition,
        );

        state.reset_waiting(now + PRE_TRANSITION_DURATION + slide_landing(), 2, false);
        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ));
    }

    #[test]
    fn suspension_pauses_and_resuming_restarts_waiting() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.reevaluate(now, true, 2, false);
        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::WaitingForTimer { .. }
        ));

        // Screen off: suspension pauses immediately and stops the timer.
        state.set_suspended(true);
        state.reevaluate(now, true, 2, false);
        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ));
        assert_eq!(state.next_delay(now, Duration::from_secs(30)), None);

        // Wake: resume restarts a fresh waiting period.
        state.set_suspended(false);
        let later = now + Duration::from_hours(1);
        state.reevaluate(later, true, 2, false);
        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::WaitingForTimer { .. }
        ));
        assert_eq!(
            state.next_delay(later, Duration::from_secs(30)),
            Some(Duration::from_secs(30)),
            "waiting must restart from resume, not from before the suspend"
        );
    }

    #[test]
    fn reset_waiting_stays_paused_while_suspended() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.set_suspended(true);

        state.reset_waiting(now, 2, false);

        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ));
        assert_eq!(state.next_delay(now, Duration::from_secs(30)), None);
    }

    #[test]
    fn covering_pauses_and_uncovering_restarts_waiting() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.reevaluate(now, true, 2, false);

        state.set_covered(true);
        state.reevaluate(now, true, 2, false);
        assert_eq!(state.next_delay(now, Duration::from_secs(30)), None);

        state.set_covered(false);
        let later = now + Duration::from_mins(5);
        state.reevaluate(later, true, 2, false);
        assert_eq!(
            state.next_delay(later, Duration::from_secs(30)),
            Some(Duration::from_secs(30)),
            "the uncovered scene must get its whole duration, not what was left"
        );
    }

    #[test]
    fn reset_waiting_stays_paused_while_covered() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.set_covered(true);

        state.reset_waiting(now, 2, false);

        assert_eq!(state.next_delay(now, Duration::from_secs(30)), None);
    }

    #[test]
    fn resuming_from_night_mode_keeps_a_covered_cycler_paused() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.set_covered(true);

        state.set_suspended(false);
        state.reevaluate(now, true, 2, false);

        assert_eq!(
            state.next_delay(now, Duration::from_secs(30)),
            None,
            "a night-mode resend must not lift the cover gate"
        );
    }

    #[test]
    fn disabling_during_transition_waits_until_next_wait_period() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_transition(now, AnimatedTransition::Slide, 1000);

        state.set_config(cycling_config(false));
        state.reevaluate(now, true, 2, false);

        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::Transition { .. }
        ));
        assert_eq!(
            state.on_timer(now + slide_landing(), Duration::from_secs(30)),
            AutomaticCyclingAction::FinishTransition,
        );

        state.reset_waiting(now + slide_landing(), 2, false);
        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ));
    }

    #[test]
    fn none_transition_finishes_straight_from_pre_transition() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(
            now,
            cycling_config_with_transition(SceneCyclingTransition::None),
        );
        state.enter_pre_transition(now);

        assert_eq!(
            state.on_timer(now + PRE_TRANSITION_DURATION, Duration::from_secs(30)),
            AutomaticCyclingAction::FinishTransition,
        );
    }

    #[test]
    fn transition_change_during_transition_defers_until_next_wait_period() {
        let now = Instant::now();
        let mut state = AutomaticCycling::new(now, cycling_config(true));
        state.enter_transition(now, AnimatedTransition::Slide, 1000);

        state.set_config(cycling_config_with_transition(SceneCyclingTransition::Fade));

        assert_eq!(state.transition(), SceneCyclingTransition::Slide);
        assert!(matches!(
            state.transition_frame(now + Duration::from_millis(150)),
            Some(TransitionFrame::Slide { .. })
        ));

        state.reset_waiting(now + slide_landing(), 2, false);
        assert_eq!(state.transition(), SceneCyclingTransition::Fade);
        assert!(matches!(
            state.phase(),
            AutomaticCyclingPhase::WaitingForTimer { .. }
        ));
    }
}
