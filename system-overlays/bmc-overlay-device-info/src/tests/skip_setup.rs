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
use crate::ui::SkipKey;

const IP: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 5);

/// A Deck at the settings step, its address on screen,
/// whose compositor takes `finish_setup` when `offered`.
fn settings_step(offered: bool) -> DeviceInfoOverlay {
    let mut overlay = overlay_with_ip(Some(IP));
    if offered {
        overlay.on_finish_setup_offered();
    }
    overlay.on_device_state(DeviceState::SetupPending, false);
    let _ = overlay.tick(t0());
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(IP),
            dialog: SkipDialog::Closed
        }
    );
    overlay
}

fn drawn(overlay: &mut DeviceInfoOverlay, key: SkipKey) -> bool {
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    overlay.render_state.element_bounds(key.key()).is_some()
}

/// Taps `key` where the last frame drew it, with the frames a tap takes.
fn tap_skip(overlay: &mut DeviceInfoOverlay, key: SkipKey) {
    assert!(drawn(overlay, key), "{key:?} is not on screen");
    let rect = overlay
        .render_state
        .element_bounds(key.key())
        .expect("BUG: drawn just above");
    let (x, y) = rect.centre();
    let _ = tap(overlay, (f64::from(x), f64::from(y)));
    let _ = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
}

fn skip_shown(overlay: &DeviceInfoOverlay) -> SetupSkip {
    let DeviceInfoView::SetupConnectInfo { skip, .. } = overlay.view() else {
        panic!("not at the settings step: {:?}", overlay.view());
    };
    skip
}

fn confirmed() -> DeviceInfoOverlay {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    tap_skip(&mut overlay, SkipKey::Confirm);
    overlay
}

#[test]
fn the_button_waits_for_the_address_it_sits_under() {
    let mut overlay = overlay_with_ip(None);
    overlay.on_finish_setup_offered();
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.screen = Screen::SetupConnectInfo {
        ip: None,
        dialog: SkipDialog::Closed,
    };
    assert_eq!(
        skip_shown(&overlay),
        SetupSkip::Unavailable,
        "the settings step still shows its connect progress, with no button on it"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn the_settings_step_offers_to_continue_with_defaults() {
    let mut overlay = settings_step(true);
    assert!(drawn(&mut overlay, SkipKey::Open));
}

/// On `bmcpkgs/stable-26.12` the button stays off even where the compositor
/// takes `finish_setup`: finishing here keeps the stored time zone, so a Deck
/// not set up at the factory would show the wrong time.
#[test]
fn the_stable_settings_step_does_not_offer_to_continue_with_defaults() {
    let mut overlay = settings_step(true);
    assert_eq!(skip_shown(&overlay), SetupSkip::Unavailable);
    assert!(!drawn(&mut overlay, SkipKey::Open));
}

#[test]
fn a_compositor_that_cannot_finish_the_setup_gets_no_button() {
    let mut overlay = settings_step(false);
    assert!(
        !drawn(&mut overlay, SkipKey::Open),
        "a press there would ask a compositor for a request it does not know"
    );
}

#[test]
fn a_miner_finishes_its_setup_in_the_browser() {
    let mut overlay = settings_step(true);
    overlay.on_platform_capabilities(PlatformCaps {
        wifi: false,
        ethernet: true,
        mining: true,
        boser_managed: true,
        cable_parks_setup_ap: true,
    });
    assert!(
        !drawn(&mut overlay, SkipKey::Open),
        "a miner's pool is set on the settings page"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn the_button_sits_whole_on_the_panel() {
    let mut overlay = settings_step(true);
    assert!(drawn(&mut overlay, SkipKey::Open));
    let button = overlay
        .render_state
        .element_bounds(SkipKey::Open.key())
        .expect("BUG: drawn just above");
    #[expect(
        clippy::cast_precision_loss,
        reason = "a panel edge is a few thousand pixels, exact in f32"
    )]
    let bottom = PANEL.height as f32;
    assert!(
        button.y + button.h < bottom,
        "{button:?} reaches the panel's bottom edge at {bottom}"
    );
}

#[test]
fn the_address_shown_ahead_of_the_settings_step_offers_no_button() {
    // The join's screen hands over to the address before bmc reports the settings step.
    let mut overlay = overlay_with_ip(Some(IP));
    overlay.on_finish_setup_offered();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "home");
    overlay.on_setup_progress(SetupStep::WifiConnectionSuccess, "");
    let _ = overlay.tick(t0());
    let _ = overlay.tick(t0() + HOLD);
    assert_eq!(
        overlay.screen,
        Screen::SetupConnectInfo {
            ip: Some(IP),
            dialog: SkipDialog::Closed
        }
    );
    assert!(
        !drawn(&mut overlay, SkipKey::Open),
        "bmc refuses to finish a setup still at the Wi-Fi step"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn the_button_asks_before_finishing() {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    assert_eq!(skip_shown(&overlay), SetupSkip::Asking);
    assert_eq!(overlay.drain_device_info_requests(), vec![]);
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn back_closes_the_dialog_without_finishing() {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    tap_skip(&mut overlay, SkipKey::Back);
    assert_eq!(skip_shown(&overlay), SetupSkip::Offered);
    assert_eq!(overlay.drain_device_info_requests(), vec![]);
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn continue_asks_the_device_to_finish_once() {
    let mut overlay = confirmed();
    assert_eq!(
        overlay.drain_device_info_requests(),
        vec![DeviceInfoRequest::FinishSetup]
    );
    tap_skip(&mut overlay, SkipKey::Confirm);
    assert_eq!(
        overlay.drain_device_info_requests(),
        vec![],
        "the pending button sends nothing more"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn back_does_nothing_while_the_device_finishes() {
    let mut overlay = confirmed();
    tap_skip(&mut overlay, SkipKey::Back);
    assert_eq!(skip_shown(&overlay), SetupSkip::Finishing);
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_failed_finish_reopens_the_dialog_to_try_again() {
    let mut overlay = confirmed();
    let _ = overlay.drain_device_info_requests();

    overlay.on_finish_setup_failed();
    assert_eq!(skip_shown(&overlay), SetupSkip::Failed);

    tap_skip(&mut overlay, SkipKey::Confirm);
    assert_eq!(
        overlay.drain_device_info_requests(),
        vec![DeviceInfoRequest::FinishSetup]
    );
}

/// Reconfigures the Wi-Fi from the tray mid-setup and joins,
/// which brings the device back to the settings step.
fn rejoin(overlay: &mut DeviceInfoOverlay) {
    overlay.on_device_state(DeviceState::WifiReconfiguration, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "home");
    overlay.on_device_state(DeviceState::SetupPending, false);
    overlay.on_setup_progress(SetupStep::WifiReconfigSuccess, "");
    let _ = overlay.tick(t0());
    let _ = overlay.tick(t0() + HOLD);
    assert!(
        matches!(
            overlay.screen,
            Screen::SetupConnectInfo { ip: Some(IP), .. }
        ),
        "not back at the settings step: {:?}",
        overlay.screen
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_dialog_left_open_is_closed_back_at_the_settings_step() {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    rejoin(&mut overlay);
    assert_eq!(
        skip_shown(&overlay),
        SetupSkip::Offered,
        "the dialog was opened about the settings step before the Wi-Fi changed"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_failure_from_before_a_rejoin_is_not_shown_again() {
    let mut overlay = confirmed();
    overlay.on_finish_setup_failed();
    rejoin(&mut overlay);
    assert_eq!(
        skip_shown(&overlay),
        SetupSkip::Offered,
        "its error is about an attempt from before the Wi-Fi changed"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn an_open_dialog_stays_open_while_the_address_is_polled() {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    let _ = overlay.tick(t0() + POLL);
    assert_eq!(
        skip_shown(&overlay),
        SetupSkip::Asking,
        "the owner has not answered the dialog yet"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_finish_sent_before_an_address_poll_is_credited_to_the_device() {
    let mut overlay = confirmed();
    let _ = overlay.tick(t0() + POLL);
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupCompleted {
            finish: SetupFinish::OnDevice
        },
        "the Continue tapped before the poll finished the setup"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn finishing_on_the_device_leaves_the_login_off_the_ready_screen() {
    let mut overlay = confirmed();
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupCompleted {
            finish: SetupFinish::OnDevice
        },
        "no browser was opened to log in to"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_setup_finished_in_the_browser_keeps_the_login() {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupCompleted {
            finish: SetupFinish::InBrowser
        }
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_browser_finishing_first_keeps_the_login_when_the_refusal_follows() {
    let mut overlay = confirmed();
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    overlay.on_finish_setup_failed();
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupCompleted {
            finish: SetupFinish::InBrowser
        },
        "the refusal says the success came from the browser"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_browser_finishing_after_a_failure_keeps_the_login() {
    let mut overlay = confirmed();
    overlay.on_finish_setup_failed();
    overlay.on_setup_progress(SetupStep::DeviceSetupSuccess, "");
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupCompleted {
            finish: SetupFinish::InBrowser
        }
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_tap_beside_the_dialog_closes_it_without_finishing() {
    let mut overlay = settings_step(true);
    tap_skip(&mut overlay, SkipKey::Open);
    let _ = tap(&mut overlay, (8.0, 8.0));
    assert_eq!(skip_shown(&overlay), SetupSkip::Offered);
    assert_eq!(overlay.drain_device_info_requests(), vec![]);
}

fn land_on(overlay: &mut DeviceInfoOverlay, key: SkipKey) {
    assert!(drawn(overlay, key), "{key:?} is not on screen");
    let (x, y) = overlay
        .render_state
        .element_bounds(key.key())
        .expect("BUG: drawn just above")
        .centre();
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(x),
        y: f64::from(y),
    });
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_finger_landing_on_the_button_asks_for_a_frame() {
    let mut overlay = settings_step(true);
    overlay.dirty = false;
    land_on(&mut overlay, SkipKey::Open);
    assert!(
        overlay.dirty,
        "the ripple starts under the finger, not at the lift"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn the_ripple_is_drawn_where_the_finger_landed() {
    let mut overlay = settings_step(true);
    land_on(&mut overlay, SkipKey::Open);
    let (x, y) = overlay
        .render_state
        .element_bounds(SkipKey::Open.key())
        .expect("BUG: the finger landed on it")
        .centre();
    let mut recorder = recorder_for(PANEL);
    let _ = overlay.render(&mut recorder, PANEL, &english(), FrameKind::Fresh);
    assert!(
        recorder
            .circles
            .iter()
            .any(|circle| (circle.cx - x).abs() < 1.0 && (circle.cy - y).abs() < 1.0),
        "no ripple spreads from ({x}, {y}): {:?}",
        recorder.circles
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn a_pressed_button_masks_its_ends_in_the_page_black() {
    let mut overlay = settings_step(true);
    land_on(&mut overlay, SkipKey::Open);
    let mut recorder = recorder_for(PANEL);
    let _ = overlay.render(&mut recorder, PANEL, &english(), FrameKind::Fresh);
    let surface = bmc_render::ui::Fill::Solid(bmc_forge_ui::Theme::default().scheme.surface);
    assert!(
        !recorder.path_fills.contains(&surface),
        "a mask in the Forge surface shows grey at the pill's ends on the black page"
    );
    assert!(
        recorder
            .path_fills
            .contains(&bmc_render::ui::Fill::Solid(bmc_render::ui::BLACK)),
        "the ripple spills past the pill's round ends without its masks"
    );
}

#[ignore = "Continue with defaults is off on bmcpkgs/stable-26.12 (OFFER_FINISH_ON_DEVICE)"]
#[test]
fn the_frame_a_finger_lands_in_starts_the_ripple() {
    let mut overlay = settings_step(true);
    land_on(&mut overlay, SkipKey::Open);
    let landed = overlay.render(
        &mut recorder_for(PANEL),
        PANEL,
        &english(),
        FrameKind::Fresh,
    );
    assert_eq!(
        overlay.render_state.press.map(|press| press.key),
        Some(SkipKey::Open.key().to_owned())
    );
    assert_eq!(
        landed.next,
        NextFrame::Rebuild,
        "every step of the ripple is drawn in a new tree"
    );
}
