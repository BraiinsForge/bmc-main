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

use super::*;
use crate::*;
use bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS;
use bmc_render::renderer::test_support::ShapingRecorder;
use std::time::{Duration, Instant};

fn idle_overlay(t0: Instant) -> SettingsTrayOverlay {
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.env = Box::new(NoNetworkEnv);
    // Drop the construction-time dirty flag the way a first render would.
    let _ = overlay.take_content_dirty();
    overlay
}

#[test]
fn an_idle_tray_wakes_only_for_the_network() {
    let t0 = Instant::now();
    let mut overlay = idle_overlay(t0);
    let t1 = t0 + Duration::from_millis(10);
    assert_eq!(overlay.tick(t1).next_wake, Some(t1 + NETWORK_REFRESH));
}

#[test]
fn a_hold_state_wakes_the_tray_when_it_changes_on_its_own() {
    let t0 = Instant::now();
    let mut overlay = idle_overlay(t0);
    overlay.button = ButtonState::Idle {
        error_since: Some(t0),
    };
    let t1 = t0 + Duration::from_millis(2_500);
    assert_eq!(
        overlay.tick(t1).next_wake,
        Some(t0 + fsm::ERROR_DISPLAY),
        "the failure message clears before the next network refresh"
    );
}

#[test]
fn a_dismissing_tray_never_wakes_in_the_past() {
    let t0 = Instant::now();
    let mut overlay = idle_overlay(t0);
    overlay.button = ButtonState::Idle {
        error_since: Some(t0),
    };
    overlay.begin_dismiss();
    let now = t0 + fsm::ERROR_DISPLAY + Duration::from_millis(20);
    let next_wake = overlay.tick(now).next_wake;
    assert!(
        next_wake.is_some_and(|wake| wake > now),
        "the hold FSMs stand still while the panel slides out, so their passed edges must not \
         wake the loop: {next_wake:?} at {now:?}"
    );
}

#[test]
fn a_press_starts_its_hold_in_the_frame_that_shows_it() {
    let (mut overlay, viewport) = tray_pressing_restart();
    let outcome = overlay.render(
        &mut ShapingRecorder::new(480.0, 320.0),
        viewport,
        &english(),
        FrameKind::Fresh,
    );
    assert!(
        matches!(overlay.restart.fsm, RestartState::Holding { .. }),
        "the touch must land on the restart button and start its hold"
    );
    assert_eq!(
        outcome.next,
        NextFrame::Replay,
        "the hold circle the frame drew asks for animation frames"
    );
}

#[test]
fn a_slide_wakes_at_the_animation_cadence() {
    let t0 = Instant::now();
    let mut overlay = idle_overlay(t0);
    overlay.on_reveal();
    let outcome = overlay.tick(t0);
    assert!(outcome.wants_render);
    assert_eq!(
        outcome.next_wake,
        Some(t0 + Duration::from_millis(DEFAULT_ANIMATION_FRAME_DELAY_MS.into()))
    );
}
