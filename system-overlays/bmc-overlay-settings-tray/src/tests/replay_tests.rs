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

use bmc_render::renderer::test_support::ShapingRecorder;

use super::*;
use crate::*;
use bmc_system_overlay::layer_check::assert_release_frees_the_layer;

fn holding_restart() -> SettingsTrayView {
    SettingsTrayView {
        status: Some(ui::Status {
            action: ui::Action::Restart,
            phase: ui::Phase::Holding(ui::Hold::new(
                Duration::from_secs(1),
                Duration::from_secs(5),
            )),
            reason: None,
        }),
        ..SettingsTrayView::resting()
    }
}

fn frame(
    state: &mut SettingsTrayRenderState,
    view: &SettingsTrayView,
    kind: FrameKind,
) -> RenderOutcome {
    let mut recorder = ShapingRecorder::new(480.0, 320.0);
    let viewport = OverlayViewport::rectangular(480, 320);
    let english = english();
    render_settings_tray(
        &mut recorder,
        viewport,
        state,
        view,
        &english,
        OverlayFrame::unlayered(kind),
    )
}

#[test]
fn a_held_button_keeps_the_tray_animating() {
    let mut state = SettingsTrayRenderState::new(Instant::now());
    let outcome = frame(&mut state, &holding_restart(), FrameKind::Fresh);
    assert_eq!(
        outcome.next,
        NextFrame::Replay,
        "the hold circle asks for frames at the animation cadence"
    );
}

/// Frames as the hosted driver drives them: a fresh frame when `tick` or the last render
/// asks for one, a replay when the last render reports something still moving,
/// and the content-changed flag taken after every paint.
#[test]
fn a_hold_with_the_finger_resting_replays_the_tray_tree() {
    const FRAMES: usize = 20;
    let (mut overlay, viewport) = tray_pressing_restart();
    let replays = drive_frames(&mut overlay, viewport, FRAMES);
    assert!(
        matches!(overlay.restart.fsm, RestartState::Holding { .. }),
        "the finger still holds Restart"
    );
    assert_eq!(
        replays,
        FRAMES - 1,
        "only the press builds a tree, and its hold starts in the same frame"
    );
}

/// The frame after a touch acts on it before it builds: a tap on Settings
/// draws Settings in that very frame, not one frame later.
#[test]
fn the_frame_after_a_tap_on_settings_already_draws_settings() {
    use bmc_render::renderer::test_support::ShapingRecorder;

    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    overlay.env = Box::new(NoNetworkEnv);
    overlay.caps = Some(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
    });
    overlay.on_alarm_management_offered();
    let viewport = OverlayViewport::rectangular(1_280, 480);
    let mut warm_up = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let label = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == "Settings")
        .expect("BUG: the Deck's main page has a Settings pill");
    let (x, y) = (
        f64::from(label.x + label.max_width / 2.0),
        f64::from(label.y + 4.0),
    );
    overlay.on_touch(TouchEvent::Down { id: 0, x, y });
    overlay.on_touch(TouchEvent::Up { id: 0 });
    let mut frame = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut frame, viewport, &english(), FrameKind::Fresh);
    assert_eq!(overlay.screen, Screen::Settings(Category::Alarms));
    assert!(
        frame
            .paragraphs
            .iter()
            .any(|paragraph| paragraph.text == "Network"),
        "the frame that took the tap draws the category column"
    );
}

#[test]
fn a_reconfigure_hold_on_the_bmm_tray_replays_its_tree() {
    const FRAMES: usize = 20;
    let (mut overlay, viewport) = tray_pressing("Reconfigure Wi-Fi");
    let replays = drive_frames(&mut overlay, viewport, FRAMES);
    assert!(
        matches!(overlay.button, ButtonState::Holding { .. }),
        "the finger still holds Reconfigure"
    );
    assert_eq!(
        replays,
        FRAMES - 1,
        "the Deck's tray-drawn ring is not drawn here, so nothing rebuilds"
    );
}

#[test]
fn a_dismiss_cancels_a_live_hold() {
    let (mut overlay, viewport) = tray_pressing_restart();
    let _ = drive_frames(&mut overlay, viewport, 3);
    assert!(matches!(overlay.restart.fsm, RestartState::Holding { .. }));

    overlay.on_preempted(true);
    assert_eq!(
        overlay.restart.fsm,
        RestartState::default(),
        "the hold can no longer complete, so its circle and notice go"
    );
    assert!(
        overlay.content_dirty(),
        "the slide reuses a frame drawn without them"
    );
}

/// Render `frames` frames, returning how many replayed the cached tree.
fn drive_frames(
    overlay: &mut SettingsTrayOverlay,
    viewport: OverlayViewport,
    frames: usize,
) -> usize {
    let mut next = NextFrame::Idle;
    let mut replays = 0;
    for _ in 0..frames {
        let tick = overlay.tick(Instant::now());
        let kind = if tick.wants_render || next != NextFrame::Replay {
            FrameKind::Fresh
        } else {
            FrameKind::AnimationOnly
        };
        next = overlay
            .render(
                &mut ShapingRecorder::new(480.0, 320.0),
                viewport,
                &english(),
                kind,
            )
            .next;
        let _ = overlay.take_content_dirty();
        replays += usize::from(overlay.render_state.tree.replayed_last_frame());
    }
    replays
}

#[test]
fn a_resting_tray_asks_for_no_animation_frames() {
    let mut state = SettingsTrayRenderState::new(Instant::now());
    let outcome = frame(&mut state, &SettingsTrayView::resting(), FrameKind::Fresh);
    assert_eq!(outcome.next, NextFrame::Idle);
}

#[test]
fn releasing_frees_the_layer_the_tray_captured() {
    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    let viewport = OverlayViewport::rectangular(1_280, 480);
    assert_release_frees_the_layer(&mut overlay, (1_280, 480), |overlay, layers| {
        let _ = overlay.render(layers, viewport, &english(), FrameKind::Fresh);
    });
}

#[test]
fn the_prewarm_leaves_no_layer_behind() {
    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    let mut layers = ShapingRecorder::new(1_280.0, 480.0).with_static_layers();
    overlay.prewarm(
        &mut layers,
        OverlayViewport::rectangular(1_280, 480),
        &english(),
    );
    assert!(
        layers.static_layer_owners().is_empty(),
        "the tray stays hidden after the prewarm, and no hide follows to free a layer"
    );
}

#[test]
fn hiding_drops_the_tray_tree() {
    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    let _ = frame(
        &mut overlay.render_state,
        &holding_restart(),
        FrameKind::Fresh,
    );
    overlay.on_hidden();
    let _ = frame(
        &mut overlay.render_state,
        &holding_restart(),
        FrameKind::AnimationOnly,
    );
    assert!(!overlay.render_state.tree.replayed_last_frame());
}

/// Whether the tray covers the scene after one frame drawn at `width` × `height`.
fn covers_after_a_frame(width: u16, height: u16) -> bool {
    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    let mut frame = ShapingRecorder::new(f32::from(width), f32::from(height));
    let _ = overlay.render(
        &mut frame,
        OverlayViewport::rectangular(width.into(), height.into()),
        &english(),
        FrameKind::Fresh,
    );
    overlay.covers_scene()
}

#[test]
fn the_deck_s_pages_cover_the_scene() {
    assert!(covers_after_a_frame(1_280, 480));
}

#[test]
fn the_compact_tray_leaves_the_scene_showing_around_its_panel() {
    assert!(!covers_after_a_frame(480, 320));
}
