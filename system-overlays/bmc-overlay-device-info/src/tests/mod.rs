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

use std::cell::RefCell;
use std::rc::Rc;

use bmc_system_overlay::{Snapshot, WifiSecurity};

use super::*;
use bmc_system_overlay::layer_check::assert_release_frees_the_layer;

mod button;
mod cable;
mod flow;
mod language;
mod lifecycle;
mod naming;
mod network_list;
mod skip_setup;
mod upgrade;
mod wifi_joins;
mod wifi_typing;

// The helpers a topic shares with the others, reached through `use super::*`.
use button::dismissed_operational;
use language::chip_center;
use lifecycle::settled_overlay;
use naming::{EYEBROW_FIRST_BOOT, EYEBROW_WIFI_RECONFIGURATION, eyebrow_drawn};
use network_list::{list_showing, list_target, list_target_on, open};
use wifi_joins::shown_failure;
use wifi_typing::{KEYBOARD_CANCEL, typing_for_home_net};

fn t0() -> Instant {
    Instant::now()
}

fn setup_ap() -> AccessPoint {
    AccessPoint {
        ssid: "Deck setup".to_owned(),
        setup_url: "http://10.0.0.21/".to_owned(),
    }
}

/// A prober the test publishes to, versioned like the real one:
/// each publish is a new version, and a reader that has folded
/// the current one in gets no re-read.
#[derive(Clone, Default)]
struct Prober(Rc<RefCell<Option<VersionedSnapshot>>>);

impl Prober {
    fn publish(&self, ip: Option<Ipv4Addr>) {
        self.publish_snapshot(ip, None);
    }

    /// The same on a board with a station network saved, which the prober
    /// reports whether or not the address on `ip` came over it.
    fn publish_joined(&self, ip: Option<Ipv4Addr>, ssid: &str) {
        self.publish_snapshot(ip, Some(ssid.to_owned()));
    }

    fn publish_snapshot(&self, ip: Option<Ipv4Addr>, station_ssid: Option<String>) {
        let mut slot = self.0.borrow_mut();
        let version = slot
            .as_ref()
            .map_or(SnapshotVersion::FIRST, |latest| latest.version.next());
        *slot = Some(VersionedSnapshot {
            version,
            snapshot: Snapshot {
                ipv4: ip,
                station_ipv4: ip,
                station_ssid,
                wifi_signal_dbm: None,
                cable_uplink: false,
            },
        });
    }
}

impl Env for Prober {
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
        let slot = self.0.borrow();
        let latest = slot.as_ref()?;
        (seen != Some(latest.version)).then(|| latest.clone())
    }
}

fn overlay_with_prober(ip: Option<Ipv4Addr>) -> (DeviceInfoOverlay, Prober) {
    let prober = Prober::default();
    prober.publish(ip);
    let overlay = DeviceInfoOverlay {
        env: Box::new(prober.clone()),
        ..DeviceInfoOverlay::default()
    };
    (overlay, prober)
}

fn overlay_with_ip(ip: Option<Ipv4Addr>) -> DeviceInfoOverlay {
    overlay_with_prober(ip).0
}

fn succeeded(kind: UpgradeKind, remaining: Duration) -> UpgradeSnapshot {
    UpgradeSnapshot {
        kind,
        state: UpgradeState::Succeeded { remaining },
    }
}

#[test]
fn releasing_frees_the_layer_a_screen_captured() {
    let mut overlay = DeviceInfoOverlay::default();
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    let viewport = OverlayViewport::rectangular(1_280, 480);
    assert_release_frees_the_layer(&mut overlay, (1_280, 480), |overlay, layers| {
        let _ = overlay.render(
            layers,
            viewport,
            &bmc_intl::formatter(bmc_intl::Language::default()),
            FrameKind::Fresh,
        );
    });
}

#[test]
fn a_failed_join_leaves_no_ssid_behind() {
    let mut overlay = wired_board(BOTH, None);
    overlay.on_device_state(DeviceState::FactoryDefault, false);
    overlay.on_setup_progress(SetupStep::ConnectingToWifi, "HomeNet");
    overlay.on_setup_progress(SetupStep::WifiConnectionFailed, "");
    // The cable goes in: the wired setup screen, then the lifecycle advances.
    overlay.on_access_point(Some(&AccessPoint {
        ssid: String::new(),
        setup_url: "http://10.33.50.103/".to_owned(),
    }));
    overlay.on_device_state(DeviceState::SetupPending, false);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting { link: Link::Cable },
        "the network the join gave up on must not be named again"
    );
}

const BOTH: Uplinks = Uplinks {
    wifi: true,
    ethernet: true,
};
const CABLE_ONLY: Uplinks = Uplinks {
    wifi: false,
    ethernet: true,
};

/// The compositor's platform event for a board with these uplinks.
fn platform_with(uplinks: Uplinks) -> PlatformCaps {
    PlatformCaps {
        wifi: uplinks.wifi,
        ethernet: uplinks.ethernet,
        ..PlatformCaps::default()
    }
}

fn wired_board(uplinks: Uplinks, ip: Option<Ipv4Addr>) -> DeviceInfoOverlay {
    let mut overlay = overlay_with_ip(ip);
    overlay.on_platform_capabilities(platform_with(uplinks));
    overlay
}

#[test]
fn a_board_reads_as_the_deck_until_the_compositor_says_otherwise() {
    let overlay = DeviceInfoOverlay::default();
    assert_eq!(overlay.device_name, "Braiins Deck");
    assert!(!overlay.miner);
    assert_eq!(overlay.uplinks, Uplinks::WIFI_ONLY);
}

#[test]
fn the_platform_events_name_the_board_and_its_uplinks() {
    let mut overlay = DeviceInfoOverlay::default();
    overlay.on_platform_capabilities(PlatformCaps {
        wifi: false,
        ethernet: true,
        mining: true,
        boser_managed: true,
        cable_parks_setup_ap: true,
    });
    overlay.on_platform_product_name("Braiins Mini Miner");
    assert_eq!(overlay.device_name, "Braiins Mini Miner");
    assert!(overlay.miner);
    assert_eq!(overlay.uplinks, CABLE_ONLY);
    assert!(overlay.dirty, "a change of wording is a change of content");
}

#[test]
fn an_ethernet_only_setup_pending_boot_waits_on_its_cable() {
    let mut overlay = wired_board(CABLE_ONLY, None);
    overlay.on_device_state(DeviceState::SetupPending, false);
    assert_eq!(
        overlay.view(),
        DeviceInfoView::SetupConnecting { link: Link::Cable }
    );
}

/// A Wi-Fi-only board whose compositor offers the Wi-Fi setup.
fn wifi_only_board() -> DeviceInfoOverlay {
    let mut overlay = wired_board(Uplinks::WIFI_ONLY, None);
    overlay.on_wifi_setup_offered();
    overlay
}

fn entry(id: u32, ssid: &str) -> WifiScanEntry {
    WifiScanEntry {
        id: bmc_system_overlay::WifiNetworkId::new(id),
        ssid: ssid.to_owned(),
        signal_dbm: -60,
        secured: true,
    }
}

/// The list screen's networks and ways, when it is the screen.
fn shown_list(overlay: &DeviceInfoOverlay) -> Option<(wifi_list::WifiList, SetupWays)> {
    let DeviceInfoView::ChooseWifi { networks, ways, .. } = overlay.view() else {
        return None;
    };
    Some((networks, ways))
}

/// The Deck panel.
const PANEL: OverlayViewport = OverlayViewport {
    width: 1_280,
    height: 480,
    shape: bmc_system_overlay::DisplayShape::Rectangular,
};

const BMM101_PANEL: OverlayViewport = OverlayViewport {
    width: 480,
    height: 320,
    shape: bmc_system_overlay::DisplayShape::Rectangular,
};

fn recorder_for(panel: OverlayViewport) -> bmc_render::renderer::test_support::ShapingRecorder {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a panel edge is a few thousand pixels, exact in f32"
    )]
    bmc_render::renderer::test_support::ShapingRecorder::new(
        panel.width as f32,
        panel.height as f32,
    )
}

/// The framework's formatter, which device-info leaves aside for its own.
fn english() -> Intl {
    bmc_intl::formatter(Language::default())
}

/// A tap at `at` as the list's screen draws it:
/// a frame for the press, then one for the release.
fn tap_drawing_the_press(overlay: &mut DeviceInfoOverlay, at: (f64, f64)) -> RenderOutcome {
    let frame = |overlay: &mut DeviceInfoOverlay| {
        overlay.render(
            &mut recorder_for(PANEL),
            PANEL,
            &english(),
            FrameKind::Fresh,
        )
    };
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: at.0,
        y: at.1,
    });
    let _ = frame(overlay);
    overlay.on_touch(TouchEvent::Up { id: 0 });
    frame(overlay)
}

/// A tap at `at` and one frame after it, which hit-tests the press and the release together.
/// The list's screen also draws a frame between them, which [`tap_drawing_the_press`] covers.
fn tap(overlay: &mut DeviceInfoOverlay, at: (f64, f64)) -> RenderOutcome {
    tap_on(overlay, PANEL, at)
}

fn tap_on(
    overlay: &mut DeviceInfoOverlay,
    panel: OverlayViewport,
    at: (f64, f64),
) -> RenderOutcome {
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: at.0,
        y: at.1,
    });
    overlay.on_touch(TouchEvent::Up { id: 0 });
    overlay.render(
        &mut recorder_for(panel),
        panel,
        &english(),
        FrameKind::Fresh,
    )
}
