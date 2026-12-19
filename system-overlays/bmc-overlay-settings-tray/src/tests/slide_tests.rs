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
use crate::slide::SLIDE_MS;
use crate::slide::SlidePhase;
use crate::*;
use std::time::{Duration, Instant};

const SURFACE: OverlayViewport = OverlayViewport {
    width: 1_280,
    height: 200,
    shape: bmc_system_overlay::DisplayShape::Rectangular,
};

#[test]
fn only_clean_slide_frames_reuse_attached_content() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_reveal();
    overlay.content_dirty = false;
    assert!(overlay.layer_shell_offset(now, SURFACE).is_some());
    assert!(overlay.can_reuse_content(now));
    overlay.content_dirty = true;
    assert!(!overlay.can_reuse_content(now));
}

#[test]
fn layer_shell_slide_keeps_its_offset_when_content_changes() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_reveal();
    overlay.content_dirty = true;
    assert_eq!(overlay.layer_shell_offset(now, SURFACE), Some(-200.0));
    assert!(!overlay.can_reuse_content(now));
    overlay.on_frame_submitted(now);
    let halfway = now + Duration::from_millis(SLIDE_MS) / 2;
    assert_eq!(overlay.layer_shell_offset(halfway, SURFACE), Some(-25.0));
    overlay.content_dirty = false;
    assert!(overlay.can_reuse_content(halfway));
    let end = now + Duration::from_millis(SLIDE_MS);
    overlay.slide.advance(end);
    overlay.on_frame_submitted(end);
    assert_eq!(overlay.layer_shell_offset(end, SURFACE), Some(0.0));
    assert!(overlay.slide.accepts_input());
    overlay.begin_dismiss();
    overlay.on_frame_submitted(end);
    assert_eq!(
        overlay.layer_shell_offset(end + Duration::from_millis(SLIDE_MS), SURFACE),
        Some(-200.0)
    );
}

#[test]
fn a_pending_reveal_hides_behind_the_height_of_each_pass() {
    let now = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, now);
    overlay.on_reveal();
    assert_eq!(
        overlay.layer_shell_offset(now, OverlayViewport::rectangular(480, 320)),
        Some(-320.0)
    );
    assert_eq!(
        overlay.layer_shell_offset(now, OverlayViewport::rectangular(1_280, 480)),
        Some(-480.0)
    );
}

#[test]
fn reveal_holds_offscreen_until_anchored_then_eases_to_zero() {
    let t0 = Instant::now();
    let mut s = Slide::default();
    s.start_reveal();
    // Pending: the clock has not started, however much time passes.
    assert!(s.offset(t0 + Duration::from_millis(500), 200.0) <= -199.0);
    assert!(s.animating(t0 + Duration::from_millis(500)));
    let t1 = t0 + Duration::from_millis(60);
    s.anchor(t1);
    assert!(s.offset(t1, 200.0) <= -199.0);
    assert!(s.offset(t1 + Duration::from_millis(200), 200.0).abs() < 1e-3);
    assert!(!s.animating(t1 + Duration::from_millis(200)));
}

#[test]
fn dismiss_holds_at_rest_until_anchored_then_eases_offscreen() {
    let t0 = Instant::now();
    let mut s = Slide::default();
    s.start_reveal();
    s.anchor(t0);
    s.start_dismiss();
    assert!(
        s.is_dismissing(),
        "pending dismiss must count as dismissing"
    );
    // Pending: panel rests at the settled position, clock not started.
    assert!(s.offset(t0 + Duration::from_millis(500), 200.0).abs() < 1e-3);
    assert!(!s.dismiss_done(t0 + Duration::from_millis(500)));
    assert!(s.reuses_content(t0 + Duration::from_millis(10), false));
    assert!(!s.reuses_content(t0 + Duration::from_millis(10), true));
    let t1 = t0 + Duration::from_millis(60);
    s.anchor(t1);
    assert!(s.offset(t1 + Duration::from_millis(400), 200.0) <= -199.0);
    assert!(s.dismiss_done(t1 + Duration::from_millis(400)));
}

#[test]
fn anchor_is_a_noop_outside_pending_phases() {
    let t0 = Instant::now();
    let mut s = Slide::default();
    s.anchor(t0);
    assert_eq!(s.phase, SlidePhase::Idle);
    s.start_reveal();
    s.anchor(t0);
    let mid = t0 + Duration::from_millis(90);
    s.anchor(mid); // must not restart the running ramp
    assert_eq!(s.phase, SlidePhase::Revealing { since: t0 });
    assert!(
        s.offset(mid, 200.0) > -199.0,
        "ramp advanced from t0, not restarted"
    );
}

#[test]
fn pending_reveal_keeps_requesting_frames_after_dirty_consumed() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.on_reveal();
    let _ = overlay.take_content_dirty();
    assert!(
        overlay.tick(t0 + Duration::from_millis(5)).wants_render,
        "a stall between reveal and first paint must not strand the pending phase"
    );
}

#[test]
fn transition_phases_discard_touch_without_dirtying_content() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);

    overlay.on_reveal();
    let _ = overlay.take_content_dirty();
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 120.0,
        y: 100.0,
    });
    assert!(
        !overlay.content_dirty(),
        "reveal-pending input must not invalidate the attached content"
    );

    overlay.slide.start_dismiss();
    overlay.on_touch(TouchEvent::Motion {
        id: 0,
        x: 120.0,
        y: 40.0,
    });
    assert!(
        !overlay.content_dirty(),
        "dismiss-pending input must not invalidate the attached content"
    );
}

#[test]
fn dismiss_swipe_arms_pending_phase_without_dirtying_release() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    let _ = overlay.take_content_dirty();

    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: 120.0,
        y: 150.0,
    });
    let _ = overlay.take_content_dirty();
    overlay.on_touch(TouchEvent::Motion {
        id: 0,
        x: 120.0,
        y: 60.0,
    });
    let _ = overlay.take_content_dirty();

    overlay.on_touch(TouchEvent::Up { id: 0 });

    assert_eq!(overlay.slide.phase, SlidePhase::DismissPending);
    assert!(
        !overlay.content_dirty(),
        "the release that starts dismissal must preserve the attached content"
    );
}

#[test]
fn first_presented_frame_anchors_the_reveal_ramp() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.on_reveal();
    let _ = overlay.take_content_dirty();
    let t1 = t0 + Duration::from_millis(60);
    overlay.on_frame_submitted(t1);
    // Half-way through the ramp measured from t1, the eased offset is
    // -0.125*height. A trigger-time anchor (t0) would be ~150/180 elapsed
    // and nearly settled (~ -0.004*height), so demand a deep mid-flight
    // offset to distinguish the two.
    let h = 200.0;
    let mid = overlay.layer_shell_offset(t1 + Duration::from_millis(90), SURFACE);
    assert!(
        mid.is_some_and(|off| off < -h / 16.0),
        "ramp must be anchored at t1, not the reveal trigger: {mid:?}"
    );
}

#[test]
fn dismiss_eases_back_offscreen_then_reports_done() {
    let t0 = Instant::now();
    let mut s = Slide::default();
    s.start_reveal();
    s.anchor(t0);
    s.start_dismiss();
    s.anchor(t0 + Duration::from_millis(200));
    assert!(s.offset(t0 + Duration::from_millis(200), 200.0).abs() < 1e-3);
    assert!(!s.dismiss_done(t0 + Duration::from_millis(200)));
    assert!(s.offset(t0 + Duration::from_millis(400), 200.0) <= -199.0);
    assert!(s.dismiss_done(t0 + Duration::from_millis(400)));
}

// The host loop can stall past the end of the reveal ramp (GPU-lock
// contention, slow widget passes). The last presented frame is then
// mid-ramp, and without a final settle frame the panel freezes short of
// the settled position until an unrelated repaint.
#[test]
fn ramp_end_between_ticks_still_renders_the_settle_frame() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.on_reveal();
    // Drop the reveal-time dirty flag the way the first paint would.
    let _ = overlay.take_content_dirty();
    overlay.on_frame_submitted(t0);
    assert!(overlay.tick(t0 + Duration::from_millis(90)).wants_render);

    // No render ran before the next tick, which lands after the ramp end:
    // the settled frame has not been presented, so one more render is due.
    let outcome = overlay.tick(t0 + Duration::from_millis(400));
    assert!(
        outcome.wants_render,
        "the settle frame at offset 0 must render even when the ramp ends between ticks"
    );
}

#[test]
fn settle_frame_reuses_content_then_a_submit_finishes_the_reveal() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.env = Box::new(NoNetworkEnv);
    overlay.on_reveal();
    let _ = overlay.take_content_dirty();
    overlay.on_frame_submitted(t0);
    // A tick after the ramp end moves the slide into the settling phase.
    let after = t0 + Duration::from_millis(400);
    assert!(overlay.tick(after).wants_render);
    assert!(overlay.can_reuse_content(after));
    assert!(
        overlay
            .layer_shell_offset(after, SURFACE)
            .is_some_and(|off| off.abs() < 1e-3),
        "settle frame must place the surface at offset 0"
    );
    // Submitting that frame completes the reveal: no further render is due.
    overlay.on_frame_submitted(after);
    assert!(!overlay.tick(after + Duration::from_millis(50)).wants_render);
    assert!(!overlay.can_reuse_content(after + Duration::from_millis(50)));
}

#[test]
fn elapsed_reveal_settles_with_reused_content() {
    let t0 = Instant::now();
    let mut s = Slide::default();
    s.start_reveal();
    s.anchor(t0);
    s.advance(t0 + Duration::from_millis(90));
    assert!(!s.needs_settle_frame(), "mid-ramp is not settling");

    let after = t0 + Duration::from_millis(300);
    s.advance(after);
    assert!(s.needs_settle_frame());
    assert!(
        s.reuses_content(after, false),
        "settle frame must reuse content"
    );
    // A content-dirty settle frame still full-paints.
    assert!(!s.reuses_content(after, true));
    assert!(s.offset(after, 200.0).abs() < 1e-3);

    s.mark_settled();
    assert!(!s.needs_settle_frame());
}

#[test]
fn dirty_frame_full_paints_then_clean_frame_reuses_content() {
    let t0 = Instant::now();
    let mut s = Slide::default();
    s.start_reveal();
    s.anchor(t0);
    let mid = t0 + Duration::from_millis(90);
    assert!(!s.reuses_content(mid, true));
    assert!(s.reuses_content(mid, false));
    assert!((-200.0..0.0).contains(&s.offset(mid, 200.0)));
    assert!(!s.reuses_content(t0 + Duration::from_millis(200), false));
}

#[test]
fn content_dirty_accessor_is_non_consuming() {
    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    assert!(overlay.content_dirty(), "constructed dirty");
    assert!(overlay.content_dirty(), "observing must not consume");
    let _ = overlay.take_content_dirty();
    assert!(!overlay.content_dirty());
}

#[test]
fn reveal_repaints_when_reset_discards_transient_ui() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    let _ = overlay.take_content_dirty();

    overlay.on_reveal();
    assert!(
        !overlay.content_dirty(),
        "resetting clean state must not invent a content change"
    );

    overlay.button = ButtonState::Holding { since: t0 };
    overlay.on_reveal();
    assert!(
        overlay.content_dirty(),
        "discarding mid-hold UI must repaint the previously rendered content"
    );
}
