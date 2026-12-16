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
use bmc_render::ui::TouchHit;

use super::*;
use crate::*;

const DECK_CAPS: bmc_system_overlay::SettingsCaps = bmc_system_overlay::SettingsCaps {
    brightness: true,
    sound: true,
    wifi_setup: true,
};

const HIT: TouchHit = TouchHit {
    x: 10.0,
    y: 10.0,
    width: 288.0,
    height: 68.0,
};

fn overlay(t0: Instant) -> SettingsTrayOverlay {
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.env = Box::new(NoNetworkEnv);
    overlay.on_capabilities(DECK_CAPS);
    overlay.on_alarm_management_offered();
    overlay
}

fn nav(overlay: &mut SettingsTrayOverlay, nav: Nav, now: Instant) {
    overlay.apply_input(
        TrayInput {
            nav: Some(nav),
            ..TrayInput::default()
        },
        now,
    );
}

fn in_settings(t0: Instant) -> SettingsTrayOverlay {
    let mut overlay = overlay(t0);
    nav(&mut overlay, Nav::OpenSettings, t0);
    overlay
}

fn touches(held: Option<&str>, click: Option<&str>) -> TouchInput {
    TouchInput {
        held: held.map(|key| (key.to_owned(), HIT)),
        click: click.map(|key| (key.to_owned(), HIT)),
        strokes: Vec::new(),
        arrived: true,
    }
}

fn alarm() -> ListedAlarm {
    ListedAlarm {
        id: "a1".to_owned(),
        hour: 7,
        minute: 0,
        days_mask: 0b1_1111,
        enabled: true,
        next_ring: None,
    }
}

#[test]
fn the_alarm_list_reaches_the_view() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    assert_eq!(overlay.view(t0, &english()).alarm_data.alarms, None);
    overlay.on_alarms(&[alarm()]);
    assert_eq!(
        overlay.view(t0, &english()).alarm_data.alarms,
        Some(vec![alarm()])
    );
}

#[test]
fn the_same_alarm_list_again_asks_for_no_repaint() {
    let mut overlay = overlay(Instant::now());
    overlay.on_alarms(&[alarm()]);
    overlay.content_dirty = false;
    overlay.on_alarms(&[alarm()]);
    assert!(!overlay.content_dirty);
}

#[test]
fn the_view_reads_the_injected_wall_clock() {
    struct FixedClock;
    impl Env for FixedClock {
        fn snapshot_if_changed(&self, _seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
            None
        }

        fn wall_clock(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH + Duration::from_hours(500_000)
        }
    }
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.env = Box::new(FixedClock);
    assert_eq!(
        overlay.view(t0, &english()).alarm_data.now,
        SystemTime::UNIX_EPOCH + Duration::from_hours(500_000)
    );
}

#[test]
fn the_12_hour_clock_reaches_the_view() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.on_time_system(TimeSystem::Hour12);
    assert_eq!(
        overlay.view(t0, &english()).alarm_data.clock,
        HourFormat::H12
    );
}

#[test]
fn an_open_editor_asks_bmc_when_its_draft_rings_and_shows_the_answer() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.on_alarms(&[]);
    let _ = overlay
        .alarms
        .on_touches(&touches(None, Some(crate::alarm_list::ADD_KEY)), &[], t0);
    let _ = overlay.tick(t0);
    let requests = overlay.drain_alarm_management_requests();
    let [AlarmManagementRequest::QueryDraftRing { serial, .. }] = requests.as_slice() else {
        panic!("expected one question about the draft, got {requests:?}");
    };
    let ring = Some(SystemTime::now() + Duration::from_hours(1));
    overlay.on_draft_ring(DraftRing {
        serial: *serial,
        ring,
    });
    assert_eq!(overlay.view(t0, &english()).alarm_data.draft_ring, ring);
}

#[test]
fn the_alarms_tile_opens_settings_on_alarms() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.apply_input(
        TrayInput::from_touches(&touches(None, Some(ui::main_page::ALARMS_KEY))),
        t0,
    );
    assert_eq!(overlay.screen, Screen::Settings(Category::Alarms));
}

#[test]
fn a_volume_drag_writes_once_per_stop_it_reaches() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.volume.value = 40;
    let drag = |fraction| TrayInput {
        volume_drag: Some(fraction),
        ..TrayInput::default()
    };
    overlay.apply_input(drag(0.41), t0);
    assert!(
        overlay.drain_settings_requests().is_empty(),
        "a finger inside the stop it started on writes nothing"
    );
    overlay.apply_input(drag(0.5), t0);
    assert_eq!(
        overlay.drain_settings_requests(),
        vec![SettingsRequest::SetVolume(50)]
    );
}

#[test]
fn night_mode_shows_the_state_it_was_turned_to_at_once() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    let tap = TrayInput {
        night_mode_tapped: true,
        ..TrayInput::default()
    };
    overlay.apply_input(tap, t0);
    let view = overlay.view(t0, &english());
    assert!(view.night_mode.is_some_and(|night| night.active));
    assert!(!view.night_pending, "a quick answer never shows the wait");
    assert!(
        overlay
            .view(t0 + PENDING_SHOWS_AFTER, &english())
            .night_pending
    );
}

#[test]
fn night_mode_confirmed_by_bmc_stops_waiting() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.apply_input(
        TrayInput {
            night_mode_tapped: true,
            ..TrayInput::default()
        },
        t0,
    );
    overlay.on_night_mode(true, Some("06:30"));
    assert!(
        !overlay
            .view(t0 + PENDING_SHOWS_AFTER, &english())
            .night_pending
    );
}

#[test]
fn night_mode_unanswered_falls_back_to_what_bmc_said() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.apply_input(
        TrayInput {
            night_mode_tapped: true,
            ..TrayInput::default()
        },
        t0,
    );
    let late = t0 + NIGHT_REQUEST_TIMEOUT;
    let _ = overlay.tick(late);
    let view = overlay.view(late, &english());
    assert!(view.night_mode.is_some_and(|night| !night.active));
}

#[test]
fn the_first_day_of_the_week_reaches_the_view() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.on_first_day_of_week(bmc_system_overlay::Weekday::Sunday);
    assert_eq!(
        overlay.view(t0, &english()).alarm_data.first_day,
        crate::ui::settings::clock::Weekday::Sunday
    );
}

#[test]
fn the_same_first_day_of_the_week_again_asks_for_no_repaint() {
    let mut overlay = overlay(Instant::now());
    overlay.on_first_day_of_week(bmc_system_overlay::Weekday::Sunday);
    overlay.content_dirty = false;
    overlay.on_first_day_of_week(bmc_system_overlay::Weekday::Sunday);
    assert!(!overlay.content_dirty);
}

#[test]
fn a_refused_restart_shakes_its_row() {
    let mut overlay = in_settings(Instant::now());
    overlay.on_restart_declined(RestartDeclined::Reason(
        bmc_system_overlay::DeclineReason::UpgradeInProgress,
    ));
    assert!(overlay.restart_motion.shake.is_some());
}

#[test]
fn a_press_on_restart_while_one_is_on_its_way_shakes_its_row() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::System), t0);
    overlay.restart = RestartState::Pending { since: t0 };
    overlay.advance_motion(&touches(Some(ui::RESTART_KEY), None), t0);
    assert!(overlay.restart_motion.shake.is_some());
}

#[test]
fn a_press_on_reconfigure_while_setup_starts_shakes_its_row() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    overlay.button = ButtonState::Pending { since: t0 };
    overlay.advance_motion(&touches(Some(ui::WIFI_RECONFIG_KEY), None), t0);
    assert!(overlay.reconfigure_motion.shake.is_some());
}

#[test]
fn a_tap_on_reconfigure_lifted_within_its_frame_shakes_as_a_short_hold_does() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    overlay.advance_motion(&touches(None, Some(ui::WIFI_RECONFIG_KEY)), t0);
    assert!(overlay.reconfigure_motion.shake.is_some());
}

#[test]
fn a_press_on_restart_held_past_its_frame_does_not_shake() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::System), t0);
    overlay.advance_motion(&touches(Some(ui::RESTART_KEY), None), t0);
    assert!(overlay.restart_motion.shake.is_none());
}

/// The tray on the Alarms page with the editor open on its one alarm.
fn editing(t0: Instant) -> SettingsTrayOverlay {
    let mut overlay = in_settings(t0);
    overlay.on_alarms(&[alarm()]);
    let _ = overlay.alarms.on_touches(
        &touches(None, Some(&crate::alarm_list::row_key("a1"))),
        &[alarm()],
        t0,
    );
    assert!(overlay.view(t0, &english()).editor.is_some());
    overlay
}

#[test]
fn a_dismiss_drops_the_ring_of_a_live_hold() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::System), t0);
    overlay.restart_motion.start(
        crate::motion::RESTART_HOLD_LENGTH,
        overlay.motion_clock.at(t0),
    );
    overlay.begin_dismiss();
    let later = overlay.motion_clock.at(t0 + Duration::from_secs(1));
    overlay.restart_motion.settle(later);
    assert_eq!(
        overlay
            .restart_motion
            .feedback(later)
            .hold
            .and_then(|hold| hold.ring),
        None
    );
}

#[test]
fn a_dismiss_drops_an_open_draft() {
    let t0 = Instant::now();
    let mut overlay = editing(t0);
    overlay.begin_dismiss();
    assert!(overlay.view(t0, &english()).editor.is_none());
}

#[test]
fn a_reveal_never_shows_an_editor_left_open() {
    let t0 = Instant::now();
    let mut overlay = editing(t0);
    overlay.on_reveal();
    assert!(overlay.view(t0, &english()).editor.is_none());
}

#[test]
fn settings_opens_on_alarms() {
    let overlay = in_settings(Instant::now());
    assert_eq!(overlay.screen, Screen::Settings(Category::Alarms));
}

#[test]
fn settings_opens_on_network_where_there_are_no_alarms() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.env = Box::new(NoNetworkEnv);
    overlay.on_capabilities(DECK_CAPS);
    nav(&mut overlay, Nav::OpenSettings, t0);
    assert_eq!(overlay.screen, Screen::Settings(Category::Network));
}

#[test]
fn a_category_tap_shows_its_page_and_back_returns_to_the_main_page() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    assert_eq!(overlay.screen, Screen::Settings(Category::Network));
    nav(&mut overlay, Nav::Back, t0);
    assert_eq!(overlay.screen, Screen::Main);
}

#[test]
fn every_reveal_starts_on_the_main_page() {
    let mut overlay = in_settings(Instant::now());
    overlay.on_reveal();
    assert_eq!(overlay.screen, Screen::Main);
}

#[test]
fn settings_outlasts_the_main_page_timeout() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    let _ = overlay.tick(t0 + INACTIVITY_TIMEOUT + Duration::from_secs(1));
    assert!(!overlay.slide.is_dismissing());
    let _ = overlay.tick(t0 + SETTINGS_INACTIVITY_TIMEOUT);
    assert!(overlay.slide.is_dismissing());
}

#[test]
fn the_main_page_keeps_its_short_timeout() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    let _ = overlay.tick(t0 + INACTIVITY_TIMEOUT);
    assert!(overlay.slide.is_dismissing());
}

fn swipe_up(overlay: &mut SettingsTrayOverlay, t0: Instant) {
    for (event, at) in [
        (
            TouchEvent::Down {
                id: 0,
                x: 640.0,
                y: 400.0,
            },
            0,
        ),
        (
            TouchEvent::Motion {
                id: 0,
                x: 640.0,
                y: 100.0,
            },
            50,
        ),
        (TouchEvent::Up { id: 0 }, 60),
    ] {
        overlay.on_touch_at(event, t0 + Duration::from_millis(at));
    }
}

#[test]
fn a_swipe_up_closes_the_main_page() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    swipe_up(&mut overlay, t0);
    assert!(overlay.slide.is_dismissing());
}

#[test]
fn a_swipe_up_leaves_settings_open() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    swipe_up(&mut overlay, t0);
    assert!(!overlay.slide.is_dismissing());
}

#[test]
fn a_press_on_a_category_ripples_until_it_fades_after_the_lift() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    let key = Category::Network.key();
    overlay.advance_motion(&touches(Some(key), None), t0);
    assert!(
        overlay.motion_moving(t0),
        "the ripple spreads under the finger"
    );
    overlay.advance_motion(&touches(None, Some(key)), t0 + FRAME);
    let faded = t0 + FRAME + Duration::from_secs(1);
    overlay.advance_motion(&TouchInput::default(), faded);
    assert!(!overlay.motion_moving(faded));
    assert_eq!(overlay.press, None);
}

#[test]
fn a_dismiss_lets_the_close_buttons_ripple_go() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.advance_motion(&touches(None, Some(ui::CLOSE_KEY)), t0);
    assert!(overlay.motion_moving(t0), "the tap ripples");
    overlay.begin_dismiss();
    assert!(
        !overlay.motion_moving(t0),
        "the slide-out needs no new tree"
    );
}

#[test]
fn a_tap_resolved_at_once_still_ripples() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.advance_motion(&touches(None, Some(ui::settings::BACK_KEY)), t0);
    assert!(overlay.view(t0, &english()).press.is_some());
}

#[test]
fn a_press_on_a_control_without_a_ripple_draws_none() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.advance_motion(&touches(Some("network_ip"), None), t0);
    assert_eq!(overlay.press, None);
}

#[test]
fn a_hold_starting_after_a_quiet_spell_starts_its_ring_from_empty() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.advance_motion(&TouchInput::default(), t0);
    // A spell shorter than the hold: a ring moved on by it would show part full.
    let later = t0 + Duration::from_secs(1);
    overlay.button = ButtonState::Holding { since: later };
    overlay.follow_reconfigure(ButtonState::default(), later);
    // The first frame the ring shows in, whenever the library lets it show:
    // 10 ms of a 5 s hold fill it by well under 1 %.
    let ring = (1..=100)
        .map(|step| later + Duration::from_millis(10 * step))
        .find_map(|at| {
            overlay.advance_motion(&TouchInput::default(), at);
            overlay
                .view(at, &english())
                .reconfigure_feedback
                .hold
                .and_then(|hold| hold.ring)
        });
    assert!(ring.is_some_and(|full| full < 0.01), "{ring:?}");
}

#[test]
fn a_deck_without_wifi_setup_never_starts_it_from_the_row() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
        wifi_setup: false,
        ..DECK_CAPS
    });
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    let viewport = OverlayViewport::rectangular(1_280, 480);
    let mut warm_up = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let title = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == "Reconfigure Wi-Fi")
        .expect("BUG: the Network page draws its hold row");
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(title.x + 10.0),
        y: f64::from(title.y + 10.0),
    });
    let _ = overlay.render(
        &mut ShapingRecorder::new(1_280.0, 480.0),
        viewport,
        &english(),
        FrameKind::Fresh,
    );
    let _ = overlay.tick(t0 + fsm::WIFI_HOLD + Duration::from_secs(1));
    assert_eq!(overlay.button, ButtonState::default());
    assert!(overlay.drain_settings_requests().is_empty());
    assert!(
        overlay.reconfigure_motion.shake.is_some(),
        "the row says no"
    );
}

#[test]
fn setup_running_when_the_tray_reopens_keeps_the_row_from_starting_it_again() {
    let t0 = Instant::now();
    let mut overlay = overlay(t0);
    overlay.on_wifi_ap(Some("Braiins-Deck-Setup"));
    overlay.on_reveal();
    nav(&mut overlay, Nav::OpenSettings, t0);
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    assert_eq!(overlay.reconfigure_hint(t0), ReconfigureHint::SetupRunning);
    let viewport = OverlayViewport::rectangular(1_280, 480);
    let mut warm_up = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let title = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == "Reconfigure Wi-Fi")
        .expect("BUG: the Network page draws its hold row");
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(title.x + 10.0),
        y: f64::from(title.y + 10.0),
    });
    let _ = overlay.render(
        &mut ShapingRecorder::new(1_280.0, 480.0),
        viewport,
        &english(),
        FrameKind::Fresh,
    );
    let _ = overlay.tick(t0 + fsm::WIFI_HOLD + Duration::from_secs(1));
    assert!(overlay.drain_settings_requests().is_empty());
}

#[test]
fn an_unavailable_row_asks_for_no_repaints() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
        wifi_setup: false,
        ..DECK_CAPS
    });
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    let _ = overlay.render(
        &mut ShapingRecorder::new(1_280.0, 480.0),
        OverlayViewport::rectangular(1_280, 480),
        &english(),
        FrameKind::Fresh,
    );
    overlay.content_dirty = false;
    assert!(!overlay.tick(t0 + Duration::from_secs(1)).wants_render);
}

#[test]
fn a_reconfigure_hold_counts_down() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.button = ButtonState::Holding { since: t0 };
    assert_eq!(
        overlay.reconfigure_hint(t0 + Duration::from_millis(2_100)),
        ReconfigureHint::Holding { seconds_left: 3 }
    );
}

#[test]
fn a_reconfigure_let_go_early_drains_and_shakes() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.button = ButtonState::Holding { since: t0 };
    overlay.follow_reconfigure(ButtonState::default(), t0);
    let released = t0 + Duration::from_secs(1);
    overlay.button = ButtonState::default();
    overlay.follow_reconfigure(ButtonState::Holding { since: t0 }, released);
    assert!(overlay.reconfigure_motion.shake.is_some());
    let feedback = overlay.view(released, &english()).reconfigure_feedback;
    assert!(
        feedback.hold.and_then(|hold| hold.ring).is_some(),
        "the ring drains from where it was"
    );
}

#[test]
fn a_quick_reconfigure_answer_never_shows_the_wait() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    overlay.button = ButtonState::Pending { since: t0 };
    assert_eq!(overlay.reconfigure_hint(t0), ReconfigureHint::Rest);
    assert_eq!(
        overlay.reconfigure_hint(t0 + PENDING_SHOWS_AFTER),
        ReconfigureHint::Starting
    );
}

#[test]
fn the_wait_showing_repaints_the_network_page() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    overlay.button = ButtonState::Pending { since: t0 };
    let early = overlay.tick(t0);
    assert_eq!(early.next_wake, Some(t0 + PENDING_SHOWS_AFTER));
    overlay.content_dirty = false;
    let shown = overlay.tick(t0 + PENDING_SHOWS_AFTER);
    assert!(shown.wants_render);
}

/// Touches through real frames: the row the Network page draws takes the hold.
#[test]
fn holding_the_reconfigure_row_starts_its_state_machine() {
    let t0 = Instant::now();
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::Network), t0);
    let viewport = OverlayViewport::rectangular(1_280, 480);
    let mut warm_up = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let title = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == "Reconfigure Wi-Fi")
        .expect("BUG: the Network page draws its hold row");
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(title.x + 10.0),
        y: f64::from(title.y + 10.0),
    });
    let outcome = overlay.render(
        &mut ShapingRecorder::new(1_280.0, 480.0),
        viewport,
        &english(),
        FrameKind::Fresh,
    );
    assert!(matches!(overlay.button, ButtonState::Holding { .. }));
    assert_eq!(
        outcome.next,
        NextFrame::Rebuild,
        "the ripple and the ring are drawn anew each frame"
    );
}

fn on_system(t0: Instant) -> SettingsTrayOverlay {
    let mut overlay = in_settings(t0);
    nav(&mut overlay, Nav::Category(Category::System), t0);
    overlay
}

/// Renders the System page and puts a finger down on its Restart row.
fn press_restart(overlay: &mut SettingsTrayOverlay) -> RenderOutcome {
    let viewport = OverlayViewport::rectangular(1_280, 480);
    let mut warm_up = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let title = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == "Restart")
        .expect("BUG: the System page draws its Restart row");
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(title.x + 10.0),
        y: f64::from(title.y + 10.0),
    });
    overlay.render(
        &mut ShapingRecorder::new(1_280.0, 480.0),
        viewport,
        &english(),
        FrameKind::Fresh,
    )
}

/// Touches through real frames: the row the System page draws takes the hold.
#[test]
fn holding_the_restart_row_starts_its_state_machine() {
    let mut overlay = on_system(Instant::now());
    let outcome = press_restart(&mut overlay);
    assert!(matches!(overlay.restart, RestartState::Holding { .. }));
    assert_eq!(
        outcome.next,
        NextFrame::Rebuild,
        "the ripple and the ring are drawn anew each frame"
    );
}

#[test]
fn a_compositor_without_restart_never_starts_it_from_the_row() {
    let t0 = Instant::now();
    let mut overlay = SettingsTrayOverlay::new(None, t0);
    overlay.env = Box::new(NoNetworkEnv);
    nav(&mut overlay, Nav::OpenSettings, t0);
    nav(&mut overlay, Nav::Category(Category::System), t0);
    let _ = press_restart(&mut overlay);
    let _ = overlay.tick(t0 + fsm::RESTART_HOLD + Duration::from_secs(1));
    assert_eq!(overlay.restart, RestartState::default());
    assert!(overlay.drain_settings_requests().is_empty());
    assert!(overlay.restart_motion.shake.is_some(), "the row says no");
}

#[test]
fn a_restart_hold_counts_down() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.restart = RestartState::Holding { since: t0 };
    assert_eq!(
        overlay.restart_hint(t0 + Duration::from_millis(2_100)),
        RestartHint::Holding { seconds_left: 3 }
    );
}

#[test]
fn a_restart_let_go_early_drains_and_shakes() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.restart = RestartState::Holding { since: t0 };
    overlay.follow_restart(RestartState::default(), t0);
    let released = t0 + Duration::from_secs(1);
    overlay.restart = RestartState::default();
    overlay.follow_restart(RestartState::Holding { since: t0 }, released);
    assert!(overlay.restart_motion.shake.is_some());
    let feedback = overlay.view(released, &english()).system.feedback;
    assert!(
        feedback.hold.and_then(|hold| hold.ring).is_some(),
        "the ring drains from where it was"
    );
}

#[test]
fn a_quick_restart_never_shows_the_wait() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.restart = RestartState::Pending { since: t0 };
    assert_eq!(overlay.restart_hint(t0), RestartHint::Rest);
    assert_eq!(
        overlay.restart_hint(t0 + PENDING_SHOWS_AFTER),
        RestartHint::Restarting
    );
}

#[test]
fn the_restart_wait_showing_repaints_the_system_page() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.restart = RestartState::Pending { since: t0 };
    let early = overlay.tick(t0);
    assert_eq!(early.next_wake, Some(t0 + PENDING_SHOWS_AFTER));
    overlay.content_dirty = false;
    let shown = overlay.tick(t0 + PENDING_SHOWS_AFTER);
    assert!(shown.wants_render);
}

#[test]
fn a_declined_restart_reaches_the_page_with_bmcs_reason() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.on_restart_declined(RestartDeclined::Reason(
        bmc_system_overlay::DeclineReason::UpgradeInProgress,
    ));
    let system = overlay.view(Instant::now(), &english()).system;
    assert_eq!(system.hint, RestartHint::Declined);
    assert_eq!(
        system.declined_reason.as_deref(),
        Some("An upgrade is in progress")
    );
}

#[test]
fn a_decline_the_tray_has_no_words_for_reads_as_a_failure() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.on_restart_declined(RestartDeclined::Unknown);
    assert_eq!(overlay.restart_hint(Instant::now()), RestartHint::Failed);
}

#[test]
fn a_restart_bmc_never_answers_fails_and_clears() {
    let t0 = Instant::now();
    let mut overlay = on_system(t0);
    overlay.restart = RestartState::Pending { since: t0 };
    let timed_out = t0 + fsm::RESTART_TIMEOUT;
    let _ = overlay.tick(timed_out);
    assert_eq!(overlay.restart_hint(timed_out), RestartHint::Failed);
    let cleared = timed_out + fsm::ERROR_DISPLAY;
    let _ = overlay.tick(cleared);
    assert_eq!(overlay.restart_hint(cleared), RestartHint::Rest);
}
