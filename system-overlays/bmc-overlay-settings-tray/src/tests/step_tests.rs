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
use crate::slider_value::{SEND_INTERVAL, STEP_ECHO_SETTLE};
use crate::*;

fn volume_up() -> TrayInput {
    TrayInput {
        volume_step: Some(Step::Up),
        ..Default::default()
    }
}

/// A step after a drag whose last stop is still held back by the throttle
/// must not be undone when that stop goes out later.
#[test]
fn a_volume_step_supersedes_a_drag_stop_not_yet_sent() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.volume.value = 50;
    let drag = |fraction| TrayInput {
        volume_drag: Some(fraction),
        ..Default::default()
    };
    overlay.apply_input(drag(0.3), t0);
    overlay.apply_input(drag(0.2), t0);
    overlay.apply_input(volume_up(), t0);
    let stepped = overlay.volume.value;
    let _ = overlay.tick(t0 + SEND_INTERVAL);
    let last = overlay.pending_requests.iter().rev().find_map(|request| {
        if let SettingsRequest::SetVolume(value) = request {
            Some(*value)
        } else {
            None
        }
    });
    assert_eq!(last, Some(stepped));
}

#[test]
fn steps_clamp_to_their_ranges() {
    assert_eq!(step_value(95, Step::Up, ui::MIN_BRIGHTNESS, 100), 100);
    assert_eq!(step_value(15, Step::Down, ui::MIN_BRIGHTNESS, 100), 10);
    assert_eq!(step_value(5, Step::Down, 0, 100), 0);
    assert_eq!(step_value(40, Step::Up, 0, 100), 50);
}

fn brightness_drag(fraction: f32) -> TrayInput {
    TrayInput {
        brightness_drag: Some(fraction),
        ..Default::default()
    }
}

/// A held finger reports a position every frame, and every write rewrites
/// the config file on flash. Only a frame reaching a new stop may write.
#[test]
fn a_brightness_drag_writes_once_per_stop_it_reaches() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.brightness.value = 50;
    for _ in 0..10 {
        overlay.apply_input(brightness_drag(0.45), t0);
    }
    assert!(
        overlay.drain_settings_requests().is_empty(),
        "ten frames inside one stop must not queue a write"
    );
    overlay.apply_input(brightness_drag(0.5), t0);
    overlay.apply_input(brightness_drag(0.5), t0);
    assert_eq!(
        overlay.drain_settings_requests(),
        vec![SettingsRequest::SetBrightness(55)],
        "reaching a stop writes once, holding there writes no more"
    );
    assert_eq!(overlay.brightness.value, 55);
}

/// A finger resting on the boundary between two stops
/// rounds to a different one every frame. The value may flap; the requests may not.
#[test]
fn a_flapping_drag_sends_at_most_one_request_per_interval() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.brightness.value = 50;
    let frames = 30;
    for frame in 0..=frames {
        let fraction = if frame % 2 == 0 { 0.5 } else { 0.45 };
        overlay.apply_input(brightness_drag(fraction), t0 + FRAME * frame);
    }
    let sent = overlay.drain_settings_requests().len();
    let span = FRAME * frames;
    #[expect(
        clippy::integer_division,
        reason = "whole intervals elapsed, plus the send at the first frame"
    )]
    let most = 1 + span.as_millis() / SEND_INTERVAL.as_millis();
    assert!(
        (2..=most).contains(&(sent as u128)),
        "{sent} requests over {span:?}: the throttle allows {most} and must let some through"
    );
}

#[test]
fn lifting_the_finger_sends_the_stop_it_left_on() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.brightness.value = 50;
    overlay.apply_input(brightness_drag(0.5), t0);
    overlay.apply_input(brightness_drag(0.55), t0 + FRAME);
    assert_eq!(
        overlay.drain_settings_requests(),
        vec![SettingsRequest::SetBrightness(55)],
        "the second stop is held back by the throttle"
    );
    overlay.on_touch_at(TouchEvent::Up { id: 0 }, t0 + 2 * FRAME);
    assert_eq!(
        overlay.drain_settings_requests(),
        vec![SettingsRequest::SetBrightness(60)],
        "the release sends it without waiting"
    );
    assert_eq!(overlay.brightness.value, 60);
}

/// A finger that stops moving raises no touch event and no render,
/// so the held-back stop has to go out on a tick, and the tick has to come.
#[test]
fn a_still_finger_gets_its_stop_on_the_tick_it_comes_due() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.env = Box::new(NoNetworkEnv);
    overlay.brightness.value = 50;
    overlay.apply_input(brightness_drag(0.5), t0);
    overlay.apply_input(brightness_drag(0.55), t0 + FRAME);
    let _ = overlay.drain_settings_requests();

    let early = t0 + SEND_INTERVAL / 2;
    let outcome = overlay.tick(early);
    assert!(overlay.drain_settings_requests().is_empty(), "not due yet");
    assert!(
        outcome
            .next_wake
            .is_some_and(|wake| wake <= t0 + SEND_INTERVAL),
        "the tick must wake by the time the stop comes due: {outcome:?}"
    );

    let _ = overlay.tick(t0 + SEND_INTERVAL);
    assert_eq!(
        overlay.drain_settings_requests(),
        vec![SettingsRequest::SetBrightness(60)]
    );
}

#[test]
fn dragging_to_the_left_end_stops_at_the_floor() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.brightness.value = 50;
    overlay.apply_input(brightness_drag(0.0), t0);
    assert_eq!(overlay.brightness.value, ui::MIN_BRIGHTNESS);
    assert_eq!(
        overlay.drain_settings_requests(),
        vec![SettingsRequest::SetBrightness(ui::MIN_BRIGHTNESS)]
    );
}

#[test]
fn a_drag_holds_the_echo_off_the_way_a_tap_does() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.brightness.value = 50;
    overlay.apply_input(brightness_drag(1.0), t0);
    overlay.on_brightness_at(50, t0 + Duration::from_millis(100));
    assert_eq!(
        overlay.brightness.value, 100,
        "the echo of the value we replaced must not snap the thumb back"
    );
}

#[test]
fn volume_taps_compound_locally_and_extend_the_settle_window() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.volume.value = 40;
    overlay.apply_input(volume_up(), t0);
    let t1 = t0 + Duration::from_millis(300);
    overlay.apply_input(volume_up(), t1);
    let t2 = t1 + Duration::from_millis(300);
    overlay.apply_input(volume_up(), t2);
    assert_eq!(overlay.volume.value, 70, "three +10 taps compound from 40");
    let sent: Vec<_> = overlay.drain_settings_requests();
    assert_eq!(
        sent,
        vec![
            SettingsRequest::SetVolume(50),
            SettingsRequest::SetVolume(60),
            SettingsRequest::SetVolume(70),
        ]
    );
    overlay.on_volume_at(50, t2 + Duration::from_millis(100));
    assert_eq!(
        overlay.volume.value, 70,
        "a stale echo inside the settle window is dropped"
    );
    assert!(
        overlay
            .volume
            .echo_blocked(t0 + STEP_ECHO_SETTLE + Duration::from_millis(100)),
        "the last tap extended the window past the first tap's deadline"
    );
    assert!(!overlay.volume.echo_blocked(t2 + STEP_ECHO_SETTLE));
}

#[test]
fn brightness_taps_compound_locally_and_extend_the_settle_window() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.brightness.value = 40;
    let brightness_up = || TrayInput {
        brightness_step: Some(Step::Up),
        ..Default::default()
    };
    overlay.apply_input(brightness_up(), t0);
    let t1 = t0 + Duration::from_millis(300);
    overlay.apply_input(brightness_up(), t1);
    let t2 = t1 + Duration::from_millis(300);
    overlay.apply_input(brightness_up(), t2);
    assert_eq!(
        overlay.brightness.value, 70,
        "three +10 taps compound from 40"
    );
    let sent: Vec<_> = overlay.drain_settings_requests();
    assert_eq!(
        sent,
        vec![
            SettingsRequest::SetBrightness(50),
            SettingsRequest::SetBrightness(60),
            SettingsRequest::SetBrightness(70),
        ]
    );
    overlay.on_brightness_at(50, t2 + Duration::from_millis(100));
    assert_eq!(
        overlay.brightness.value, 70,
        "a stale echo inside the settle window is dropped"
    );
    assert!(
        overlay
            .brightness
            .echo_blocked(t0 + STEP_ECHO_SETTLE + Duration::from_millis(100)),
        "the last tap extended the window past the first tap's deadline"
    );
    assert!(!overlay.brightness.echo_blocked(t2 + STEP_ECHO_SETTLE));
}

#[test]
fn boundary_taps_stay_clamped_but_still_send() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.volume.value = 100;
    overlay.brightness.value = ui::MIN_BRIGHTNESS;
    overlay.apply_input(volume_up(), now);
    overlay.apply_input(
        TrayInput {
            brightness_step: Some(Step::Down),
            ..Default::default()
        },
        now,
    );
    assert_eq!(overlay.volume.value, 100);
    assert_eq!(overlay.brightness.value, ui::MIN_BRIGHTNESS);
    let sent: Vec<_> = overlay.drain_settings_requests();
    assert_eq!(
        sent,
        vec![
            SettingsRequest::SetVolume(100),
            SettingsRequest::SetBrightness(ui::MIN_BRIGHTNESS),
        ],
        "a tap at the clamp boundary re-sends the clamped absolute value"
    );
}

#[test]
fn close_tap_starts_the_dismiss_slide_next_tick() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.apply_input(
        TrayInput {
            close_tapped: true,
            ..Default::default()
        },
        now,
    );
    let outcome = overlay.tick(now + Duration::from_millis(1));
    assert!(overlay.slide.is_dismissing());
    assert!(
        outcome.visible,
        "the surface stays mapped while sliding out"
    );
}

#[test]
fn held_finger_defers_inactivity_dismiss_until_release() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);

    // Finger down, then held perfectly still: libinput emits no further
    // touch events, so on_touch never runs again to refresh the timer.
    overlay.on_touch_at(
        TouchEvent::Down {
            id: 0,
            x: 120.0,
            y: 300.0,
        },
        t0,
    );

    // A tick well past the inactivity timeout must not dismiss while the
    // finger is still down — the in-progress touch counts as activity.
    let _ = overlay.tick(t0 + INACTIVITY_TIMEOUT + Duration::from_secs(5));
    assert!(
        !overlay.slide.is_dismissing(),
        "the tray must not dismiss out from under a held finger"
    );

    // Release in place (no swipe): the touch ends and the timeout starts
    // counting fresh from finger-up.
    let released = t0 + INACTIVITY_TIMEOUT + Duration::from_secs(5);
    overlay.on_touch_at(TouchEvent::Up { id: 0 }, released);
    let _ = overlay.tick(released + Duration::from_millis(1));
    assert!(
        !overlay.slide.is_dismissing(),
        "the inactivity window restarts from finger-up"
    );

    // Once the window elapses after release, the tray dismisses as before.
    let _ = overlay.tick(released + INACTIVITY_TIMEOUT + Duration::from_millis(1));
    assert!(
        overlay.slide.is_dismissing(),
        "the tray still auto-dismisses once idle after the touch ends"
    );
}

#[test]
fn a_reconfigure_awaiting_its_outcome_keeps_the_tray_up_to_show_a_failure() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.button = ButtonState::Pending { since: t0 };

    let _ = overlay.tick(t0 + INACTIVITY_TIMEOUT + Duration::from_secs(1));
    assert!(
        !overlay.slide.is_dismissing(),
        "the tray must not close while the AP may still come up"
    );

    let failed = t0 + fsm::RECONFIGURE_TIMEOUT;
    let _ = overlay.tick(failed);
    assert_eq!(
        overlay.notice(failed).map(|(_, phase)| phase),
        Some(ui::Phase::Failed)
    );
    assert!(
        !overlay.slide.is_dismissing(),
        "the failure must stay on screen"
    );

    let cleared = failed + fsm::ERROR_DISPLAY;
    let _ = overlay.tick(cleared);
    assert_eq!(overlay.notice(cleared), None);
    let _ = overlay.tick(failed + INACTIVITY_TIMEOUT + Duration::from_millis(1));
    assert!(
        overlay.slide.is_dismissing(),
        "the inactivity window counts from the notice clearing"
    );
}

#[test]
fn cancelled_touch_still_auto_dismisses() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);

    // Finger down, then the compositor cancels the sequence (no Up): the
    // Cancel arm must clear touch_track, otherwise the leaked Some would
    // refresh last_interaction every tick and the tray never dismisses.
    overlay.on_touch_at(
        TouchEvent::Down {
            id: 0,
            x: 120.0,
            y: 300.0,
        },
        t0,
    );
    overlay.on_touch_at(TouchEvent::Cancel, t0 + Duration::from_millis(1));

    // With the track cleared, the inactivity window elapses and dismisses.
    let _ = overlay.tick(t0 + INACTIVITY_TIMEOUT + Duration::from_millis(1));
    assert!(
        overlay.slide.is_dismissing(),
        "a cancelled touch must not wedge the inactivity timer open"
    );
}
