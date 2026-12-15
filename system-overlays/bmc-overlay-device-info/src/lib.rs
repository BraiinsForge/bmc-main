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

//! Fullscreen device-info overlay: the first-boot setup flow, WiFi
//! reconfiguration, and operational-boot connect info.
//!
//! bmc owns the lifecycle and drives this overlay over `deck_device_info_v1`
//! (`device_state`, `setup_progress`, `access_point`); the displayed address
//! comes from the connectivity prober's station IP. Every screen-hold timer
//! lives here; bmc emits transitions the moment they happen.
//! What the board is and what it can connect with come over `deck_platform_v1`,
//! so the overlay never reads the hardware profile itself.

#[cfg(any(test, feature = "scene"))]
pub mod fixtures;
mod icons;
mod motion;
mod skip_flow;
mod text_entry;
mod ui;
mod wifi_flow;
pub mod wifi_list;
mod wifi_setup;

pub use ui::{
    BrowserSetup, DeviceInfoRenderState, DeviceInfoView, FailedJoin, FlowKind, JoinFailure,
    LanguageSwitch, Link, ManualScreen, ManualTap, ManualWifi, SECURITY_CHOICES, SetupFinish,
    SetupMode, SetupSkip, SetupWays, Uplinks, WifiTap, render_device_info,
};

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use bmc_intl::{Intl, Localized};
use bmc_render::renderer::Renderer;
use bmc_system_overlay::{
    AccessPoint, DeviceInfoRequest, DeviceState, FrameKind, Language, Layer, LayerConfig,
    LocalizationRequest, NextFrame, OverlayFrame, OverlayViewport, PlatformCaps, RenderOutcome,
    SetupStep, SnapshotVersion, SystemOverlay, TickOutcome, TouchEvent, TreeUi, UpgradeKind,
    UpgradeSnapshot, UpgradeState, VersionedSnapshot, WifiJoinAnswer, WifiJoinTicket,
    WifiScanEntry, WifiSetupRequest,
};

use skip_flow::{OnDeviceFinish, SkipDialog};
pub use text_entry::{TextEntry, TextFrame, Typing, render_text_entry};
use wifi_setup::WifiSetup;

/// Generic screen hold (legacy `SCREEN_DURATION`): connected, completed,
/// setup-error, and post-upgrade success screens.
const HOLD: Duration = Duration::from_secs(5);
/// How long the operational connect-info stays up before auto-dismiss.
const SUCCESS_VISIBLE_FOR: Duration = Duration::from_secs(10);
/// How long the operational failure screen stays up before auto-dismiss.
const FAILURE_VISIBLE_FOR: Duration = Duration::from_secs(5);
/// How long an operational boot waits for an IP before showing failure.
const WAIT_FOR_IP: Duration = Duration::from_secs(20);
/// How long an unresolved setup failure holds a device whose setup is done.
/// Long enough to read and act on, and no longer:
/// the tray also shows a setup AP that is still up,
/// so this screen is not the only record of the failure.
const FATAL_SCREEN_TIMEOUT: Duration = Duration::from_mins(1);
/// Snapshot re-read (wake) cadence while a screen depends on prober state.
const POLL: Duration = Duration::from_secs(1);
/// One keyboard frame per refresh of the Deck's panel.
const KEYBOARD_FRAME_DELAY_MS: u32 = 16;
/// How long a board on its cable keeps a connect-info address the prober no longer sees:
/// long enough to ride out a lease renew,
/// short enough that a pulled cable does not leave a dead wizard URL on the screen.
/// Longer than bmc's grace on the setup-AP screen (`SETUP_URL_CLEAR_AFTER`
/// refreshes, in `bmc/src/startup.rs`), which covers the same pulled cable one
/// screen earlier: that one has an AP coming up behind it, this one only the
/// next lease.
const ADDRESS_LOSS_GRACE: Duration = Duration::from_secs(10);

/// Injected connectivity source so the state machine is unit-testable.
trait Env {
    /// Latest snapshot and its version when the content changed since `seen`
    /// (`None` = nothing seen yet); `None` otherwise.
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot>;
}

struct OsEnv;
impl Env for OsEnv {
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
        bmc_system_overlay::snapshot_if_changed(seen)
    }
}

/// Which flow the device lifecycle selects. Mirrors `DeviceState`, plus
/// `Unknown` for before the first `device_state` event (nothing is shown
/// until then).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Unknown,
    FactoryDefault,
    WifiReconfiguration,
    /// Configured but setup unfinished: bmc joins WiFi on its own.
    SetupPending,
    Operational,
}

impl From<DeviceState> for Mode {
    fn from(state: DeviceState) -> Self {
        match state {
            DeviceState::FactoryDefault => Mode::FactoryDefault,
            DeviceState::WifiReconfiguration => Mode::WifiReconfiguration,
            DeviceState::SetupPending => Mode::SetupPending,
            DeviceState::Operational => Mode::Operational,
        }
    }
}

impl Mode {
    /// Whether the wizard has been finished on this device,
    /// so a screen may step aside to the scenes. Mid-setup it holds instead:
    /// the scenes are there, but stepping aside would hide the wizard.
    fn setup_done(self) -> bool {
        match self {
            Mode::WifiReconfiguration | Mode::Operational => true,
            Mode::FactoryDefault | Mode::SetupPending | Mode::Unknown => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    /// Lifecycle unknown yet — stay unmapped rather than guess a flow.
    Hidden,
    SetupStart,
    /// The setup AP is being torn down and the device continues over its wired uplink.
    SetupSwitching,
    SetupConnecting,
    SetupConnected {
        since: Instant,
    },
    /// Setup connect-info. Carries the address rather than reading the prober
    /// live, so a momentary loss cannot drop the screen back to connect progress.
    /// A wired SetupPending boot does drop it after `ADDRESS_LOSS_GRACE`
    /// (see `drop_lost_address`).
    SetupConnectInfo {
        ip: Option<Ipv4Addr>,
        dialog: SkipDialog,
    },
    SetupCompleted {
        since: Instant,
        finish: SetupFinish,
    },
    /// A join failed. In the AP flows the returning AP ends it;
    /// an operational device has no AP to wait for, so there it times out
    /// (see [`DeviceInfoOverlay::failure_dismissible`]).
    SetupError {
        since: Instant,
    },
    /// Setup failure the overlay cannot resolve.
    /// `restarting` says whether bmc resolves it by restarting the device.
    /// A restart is worth waiting out, so that variant holds.
    /// The other steps aside once the user has had time to read it,
    /// but only once the setup is done (`Mode::setup_done`).
    SetupFatal {
        since: Instant,
        restarting: bool,
    },
    OpConnecting {
        since: Instant,
    },
    /// Post-firmware-upgrade success, the operational flow's opening screen.
    OpUpgraded {
        since: Instant,
    },
    OpSuccess {
        since: Instant,
        ip: Ipv4Addr,
    },
    OpFailed {
        since: Instant,
    },
    /// Handed off to scenes (unmapped). Setup events revive the flow.
    Done,
}

impl Screen {
    /// Whether a setup flow is live on screen. A restarting fatal counts:
    /// bmc is rebooting the device, and this is the last thing the user
    /// sees before it does. A dismissible fatal does not: that flow died there.
    fn setup_in_progress(self) -> bool {
        matches!(
            self,
            Screen::SetupStart
                | Screen::SetupSwitching
                | Screen::SetupConnecting
                | Screen::SetupConnected { .. }
                | Screen::SetupConnectInfo { .. }
                | Screen::SetupCompleted { .. }
                | Screen::SetupError { .. }
                | Screen::SetupFatal {
                    restarting: true,
                    ..
                }
        )
    }

    fn visible(self) -> bool {
        !matches!(self, Screen::Hidden | Screen::Done)
    }
}

/// The flow `screen` belongs to.
///
/// The lifecycle names it, except on Operational, which a set-up device's
/// joins run on and which bmc reaches while a wizard's closing screens
/// are still up: there the screen decides.
fn flow_kind(screen: Screen, mode: Mode) -> FlowKind {
    match mode {
        Mode::WifiReconfiguration => FlowKind::WifiReconfiguration,
        Mode::Operational => match screen {
            Screen::SetupConnectInfo { .. } | Screen::SetupCompleted { .. } => FlowKind::FirstBoot,
            Screen::Hidden
            | Screen::SetupStart
            | Screen::SetupSwitching
            | Screen::SetupConnecting
            | Screen::SetupConnected { .. }
            | Screen::SetupError { .. }
            | Screen::SetupFatal { .. }
            | Screen::OpConnecting { .. }
            | Screen::OpUpgraded { .. }
            | Screen::OpSuccess { .. }
            | Screen::OpFailed { .. }
            | Screen::Done => FlowKind::WifiReconfiguration,
        },
        Mode::FactoryDefault | Mode::SetupPending | Mode::Unknown => FlowKind::FirstBoot,
    }
}

/// Advance the screen's own timers for one tick.
/// Pure; returns the next screen and whether it changed.
fn step(screen: Screen, mode: Mode, now: Instant, station_ip: Option<Ipv4Addr>) -> (Screen, bool) {
    let next = match screen {
        Screen::SetupSwitching => {
            // Left by the lifecycle, not a timer: the switchover
            // is done once the device has advanced past the setup AP.
            // A set-up device redoing its Wi-Fi advances to Operational,
            // where its cable's address is what the operational flow shows.
            match mode {
                Mode::SetupPending => Screen::SetupConnecting,
                Mode::Operational => Screen::OpConnecting { since: now },
                Mode::FactoryDefault | Mode::WifiReconfiguration | Mode::Unknown => screen,
            }
        }
        Screen::SetupConnecting => {
            // Only a SetupPending boot self-advances on the address:
            // in AP mode the join outcome arrives as an explicit setup event.
            if mode == Mode::SetupPending && station_ip.is_some() {
                Screen::SetupConnectInfo {
                    ip: station_ip,
                    dialog: SkipDialog::Closed,
                }
            } else {
                screen
            }
        }
        Screen::SetupConnected { since } => {
            if now.duration_since(since) >= HOLD {
                // An operational device shows its new address,
                // since the browser that asked for the join lost the device on the way.
                // A reconfiguration whose lifecycle has not caught up steps aside,
                // since it may still turn out to be mid-setup.
                // A first boot still has the wizard to finish,
                // and so has a reconfiguration begun mid-setup,
                // whose join leaves the lifecycle on SetupPending.
                if mode == Mode::Operational {
                    station_ip.map_or(Screen::Done, |ip| Screen::OpSuccess { since: now, ip })
                } else if mode.setup_done() {
                    Screen::Done
                } else {
                    Screen::SetupConnectInfo {
                        ip: station_ip,
                        dialog: SkipDialog::Closed,
                    }
                }
            } else {
                screen
            }
        }
        Screen::SetupCompleted { since, .. } => {
            if now.duration_since(since) >= HOLD {
                Screen::Done
            } else {
                screen
            }
        }
        Screen::OpConnecting { since } => {
            if let Some(ip) = station_ip {
                Screen::OpSuccess { since: now, ip }
            } else if now.duration_since(since) >= WAIT_FOR_IP {
                Screen::OpFailed { since: now }
            } else {
                screen
            }
        }
        Screen::OpUpgraded { since } => {
            if now.duration_since(since) >= HOLD {
                Screen::OpConnecting { since: now }
            } else {
                screen
            }
        }
        Screen::OpSuccess { since, ip: shown } => {
            if now.duration_since(since) >= SUCCESS_VISIBLE_FOR {
                Screen::Done
            } else {
                // Track an address change, but keep the last-known IP
                // through a transient DHCP loss so the screen does not flicker.
                // A short acquire-then-lose can therefore show a stale IP
                // for up to SUCCESS_VISIBLE_FOR; accepted.
                let ip = station_ip.unwrap_or(shown);
                Screen::OpSuccess { since, ip }
            }
        }
        Screen::OpFailed { since } => {
            if now.duration_since(since) >= FAILURE_VISIBLE_FOR {
                Screen::Done
            } else {
                screen
            }
        }
        Screen::SetupConnectInfo { ip: shown, dialog } => Screen::SetupConnectInfo {
            ip: station_ip.or(shown),
            dialog,
        },
        Screen::SetupFatal {
            since,
            restarting: false,
        } if mode.setup_done() && now.duration_since(since) >= FATAL_SCREEN_TIMEOUT => Screen::Done,
        Screen::SetupError { since }
            if mode == Mode::Operational && now.duration_since(since) >= FAILURE_VISIBLE_FOR =>
        {
            Screen::Done
        }
        Screen::Hidden
        | Screen::SetupStart
        | Screen::SetupError { .. }
        | Screen::SetupFatal { .. }
        | Screen::Done => screen,
    };
    let changed = next != screen;
    (next, changed)
}

/// The operational flow's opening screen for a boot that follows an upgrade.
fn operational_entry(post_upgrade: Option<UpgradeKind>, now: Instant) -> Screen {
    match post_upgrade {
        Some(UpgradeKind::Firmware) => Screen::OpUpgraded { since: now },
        // A package activation only restarted the compositor — the network
        // never dropped, so a connection screen would be stale noise.
        Some(UpgradeKind::Packages) => Screen::Done,
        Some(_) | None => Screen::OpConnecting { since: now },
    }
}

enum NextWake {
    At(Instant),
    Poll,
}

/// The earliest instant `step` could produce a different screen,
/// `None` when only external events can move it.
fn next_deadline(screen: Screen, mode: Mode) -> Option<NextWake> {
    match screen {
        Screen::SetupConnecting | Screen::SetupSwitching => {
            (mode == Mode::SetupPending).then_some(NextWake::Poll)
        }
        Screen::SetupConnected { since }
        | Screen::SetupCompleted { since, .. }
        | Screen::OpUpgraded { since } => Some(NextWake::At(since + HOLD)),
        // The shown address may still change (late DHCP), so keep polling.
        Screen::SetupConnectInfo { .. }
        | Screen::OpConnecting { .. }
        | Screen::OpSuccess { .. } => Some(NextWake::Poll),
        Screen::OpFailed { since } => Some(NextWake::At(since + FAILURE_VISIBLE_FOR)),
        Screen::SetupFatal {
            since,
            restarting: false,
        } => mode
            .setup_done()
            .then_some(NextWake::At(since + FATAL_SCREEN_TIMEOUT)),
        Screen::SetupError { since } => {
            (mode == Mode::Operational).then_some(NextWake::At(since + FAILURE_VISIBLE_FOR))
        }
        Screen::Hidden | Screen::SetupStart | Screen::SetupFatal { .. } | Screen::Done => None,
    }
}

pub struct DeviceInfoOverlay {
    screen: Screen,
    mode: Mode,
    ap: Option<AccessPoint>,
    /// Target SSID from the `connecting_to_wifi` event;
    /// preferred over the prober's saved-network SSID while set.
    target_ssid: Option<String>,
    station_ip: Option<Ipv4Addr>,
    station_ssid: Option<String>,
    /// When the prober stopped seeing the address a connect-info screen shows;
    /// see [`Self::drop_lost_address`].
    address_lost_since: Option<Instant>,
    /// Which upgrade this startup follows, from a terminal success snapshot;
    /// `None` for an ordinary boot.
    post_upgrade: Option<UpgradeKind>,
    snapshot_version: Option<SnapshotVersion>,
    /// Latched "content changed" from events between ticks.
    dirty: bool,
    render_state: DeviceInfoRenderState,
    /// Product display name the screens address the user with
    /// ("Braiins Deck", "Braiins Mini Miner", ...).
    device_name: String,
    /// Whether this is a mining product; picks the device artwork.
    miner: bool,
    /// Which uplinks the board has,
    /// so a screen waiting on a connection can tell a Wi-Fi join from a cable,
    /// and a board without Wi-Fi is never asked to join one.
    uplinks: Uplinks,
    wifi: WifiSetup,
    on_device: OnDeviceFinish,
    /// Whether the device offers its languages, as it does by naming them.
    /// A device that never does gets no switch.
    offers_languages: bool,
    /// The offered language the device speaks:
    /// `None` until it says, and while it speaks none of them.
    language: Option<Language>,
    /// The language a tap asked for,
    /// shown as current until the device answers.
    chosen: Option<Language>,
    localized: Localized,
    /// The switch's request since the framework last drained it.
    /// A newer pick replaces it.
    pending_request: Option<LocalizationRequest>,
    /// Where the gesture under way went on its press.
    gesture: Option<TouchRoute>,
    env: Box<dyn Env>,
}

/// The two ways the screens take a touch: controls hit-tested in the tree
/// (the language switch's chips and the network list's),
/// or a press anywhere acting on the screen as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TouchRoute {
    Tree,
    Screen,
}

impl std::fmt::Debug for DeviceInfoOverlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceInfoOverlay")
            .field("screen", &self.screen)
            .field("mode", &self.mode)
            .field("ap", &self.ap)
            .field("station_ip", &self.station_ip)
            .field("post_upgrade", &self.post_upgrade)
            .finish_non_exhaustive()
    }
}

impl Default for DeviceInfoOverlay {
    fn default() -> Self {
        // Until the compositor says otherwise the screens read as the Deck's,
        // which they were written for. A v1 compositor never sends the name.
        Self {
            screen: Screen::Hidden,
            mode: Mode::Unknown,
            ap: None,
            target_ssid: None,
            station_ip: None,
            station_ssid: None,
            address_lost_since: None,
            post_upgrade: None,
            snapshot_version: None,
            dirty: false,
            render_state: DeviceInfoRenderState::new(Instant::now()),
            device_name: "Braiins Deck".to_owned(),
            miner: false,
            uplinks: Uplinks::WIFI_ONLY,
            wifi: WifiSetup::default(),
            on_device: OnDeviceFinish::default(),
            offers_languages: false,
            language: None,
            chosen: None,
            localized: Localized::new(),
            pending_request: None,
            gesture: None,
            env: Box::new(OsEnv),
        }
    }
}

impl DeviceInfoOverlay {
    /// The network the setup flow is joining: the target named by the event
    /// where there is one, else the saved station network, which is what
    /// a SetupPending boot has, since it never sees a `connecting_to_wifi`.
    ///
    /// Setup screens only. The operational screens describe the network
    /// the device is configured for, so they read the prober directly
    /// rather than inherit a join target that has outlived its flow.
    fn setup_ssid(&self) -> Option<String> {
        self.target_ssid
            .clone()
            .or_else(|| self.station_ssid.clone())
    }

    /// What a screen waiting on a connection is waiting for.
    /// A Wi-Fi join is under way when the board has Wi-Fi and a network to name;
    /// otherwise a board with an ethernet port waits on its cable.
    /// A board without one has nothing else to wait on, so it always reads as Wi-Fi.
    fn link_for(&self, ssid: Option<String>) -> Link {
        if self.uplinks.ethernet && !(self.uplinks.wifi && ssid.is_some()) {
            Link::Cable
        } else {
            Link::Wifi { ssid }
        }
    }

    /// Whether the current failure screen can be sent away,
    /// by touch or by its own timeout. Both paths ask this one question,
    /// so the close glyph never advertises a dismissal the touch handler refuses.
    fn failure_dismissible(&self) -> bool {
        match self.screen {
            Screen::SetupFatal {
                restarting: false, ..
            } => self.mode.setup_done(),
            Screen::SetupError { .. } => self.mode == Mode::Operational,
            Screen::Hidden
            | Screen::SetupStart
            | Screen::SetupSwitching
            | Screen::SetupConnecting
            | Screen::SetupConnected { .. }
            | Screen::SetupConnectInfo { .. }
            | Screen::SetupCompleted { .. }
            | Screen::SetupFatal { .. }
            | Screen::OpConnecting { .. }
            | Screen::OpUpgraded { .. }
            | Screen::OpSuccess { .. }
            | Screen::OpFailed { .. }
            | Screen::Done => false,
        }
    }

    /// The switch the screen shows: only through the first setup,
    /// and only on a device that offers its languages.
    /// A set-up device redoing its Wi-Fi has Settings for that, and the owner has already chosen.
    fn language_switch(&self) -> LanguageSwitch {
        if self.offers_languages
            && !self.mode.setup_done()
            && ui::offers_language_switch(&self.view())
        {
            LanguageSwitch::Shown {
                current: self.chosen.or(self.language),
            }
        } else {
            LanguageSwitch::Hidden
        }
    }

    /// Which half of the screen's touch handling `event`'s gesture belongs to,
    /// decided by its press: a screen change mid-gesture does not split it.
    fn touch_route(&mut self, event: TouchEvent) -> Option<TouchRoute> {
        match event {
            TouchEvent::Down { .. } => {
                // A screen with the switch or the list never dismisses,
                // so its touches are all its controls'.
                let route = if self.language_switch() == LanguageSwitch::Hidden
                    && !self.shows_wifi_list()
                    && !self.shows_skip_button()
                {
                    TouchRoute::Screen
                } else {
                    TouchRoute::Tree
                };
                self.gesture = Some(route);
                self.gesture
            }
            TouchEvent::Motion { .. } => self.gesture,
            TouchEvent::Up { .. } | TouchEvent::Cancel => self.gesture.take(),
        }
    }

    fn render_screen(
        &mut self,
        r: &mut dyn Renderer,
        viewport: OverlayViewport,
        frame: FrameKind,
    ) -> RenderOutcome {
        let view = self.view();
        let switch = self.language_switch();
        let drawn = render_device_info(
            r,
            viewport.size(),
            &mut self.render_state,
            &view,
            self.localized.intl(),
            &self.device_name,
            self.miner,
            flow_kind(self.screen, self.mode),
            switch,
            OverlayFrame::on_surface(frame),
        );
        if let Some(page) = drawn.shown_page {
            self.wifi.keep_shown_page(page);
        }
        // The language already shown asks for nothing:
        // re-asking would only round-trip a no-op.
        // Any other is marked current at once, since
        // the answer takes a save and a broadcast.
        let already_current = |language| {
            switch
                == LanguageSwitch::Shown {
                    current: Some(language),
                }
        };
        if let Some(language) = drawn.picked.filter(|&language| !already_current(language)) {
            tracing::info!(%language, "device-info overlay asks for a language");
            self.chosen = Some(language);
            self.pending_request = Some(LocalizationRequest::SetLanguage(language));
            return RenderOutcome {
                next: NextFrame::Rebuild,
                ..drawn.outcome
            };
        }
        if let Some(key) = drawn.skip_tap
            && self.tap_skip(key)
        {
            return RenderOutcome {
                next: NextFrame::Rebuild,
                ..drawn.outcome
            };
        }
        let tapped = drawn.wifi_tap.is_some();
        if let Some(tap) = drawn.wifi_tap {
            self.wifi.act_on(tap);
            if self.wifi.typing() {
                self.render_state.tree.restart();
            }
            self.follow_join();
        }
        // A tap shows on the frame after the one that saw it.
        if tapped {
            return RenderOutcome {
                next: NextFrame::Rebuild,
                ..drawn.outcome
            };
        }
        drawn.outcome
    }

    #[must_use]
    fn view(&self) -> DeviceInfoView {
        match self.screen {
            Screen::Hidden | Screen::Done => DeviceInfoView::Done,
            Screen::SetupStart if self.shows_wifi_list() => match self.wifi.manual() {
                Some(manual) => DeviceInfoView::ManualWifi(manual),
                None => DeviceInfoView::ChooseWifi {
                    networks: self.wifi.list(self.ap.as_ref().map(|ap| ap.ssid.as_str())),
                    page: self.wifi.page(),
                    refreshing: self.wifi.refreshing(),
                    ways: self.setup_ways(),
                    uplinks: self.uplinks,
                    failure: self.wifi.failure().cloned(),
                },
            },
            Screen::SetupStart => DeviceInfoView::SetupStart {
                ap: self.ap.clone(),
                uplinks: self.uplinks,
            },
            Screen::SetupSwitching => DeviceInfoView::TurningApOff,
            Screen::SetupConnecting => DeviceInfoView::SetupConnecting {
                link: self.link_for(self.setup_ssid()),
            },
            Screen::SetupConnected { .. } => DeviceInfoView::SetupConnected {
                ssid: self.setup_ssid(),
            },
            Screen::SetupConnectInfo { ip, dialog } => DeviceInfoView::SetupConnectInfo {
                ip,
                link: self.link_for(self.setup_ssid()),
                skip: self.setup_skip(ip, dialog),
            },
            Screen::SetupCompleted { finish, .. } => DeviceInfoView::SetupCompleted { finish },
            Screen::SetupError { .. } => DeviceInfoView::SetupError {
                dismissible: self.failure_dismissible(),
            },
            Screen::SetupFatal { restarting, .. } => DeviceInfoView::SetupFatal {
                restarting,
                dismissible: self.failure_dismissible(),
            },
            Screen::OpUpgraded { .. } => DeviceInfoView::UpgradeSuccess,
            Screen::OpConnecting { .. } => DeviceInfoView::Connecting {
                link: self.link_for(self.station_ssid.clone()),
            },
            Screen::OpSuccess { ip, .. } => DeviceInfoView::Success { ip },
            Screen::OpFailed { .. } => DeviceInfoView::Failed {
                link: self.link_for(self.station_ssid.clone()),
            },
        }
    }

    /// Take a setup connect-info address off the screen
    /// once a board running on its cable has gone [`ADDRESS_LOSS_GRACE`]
    /// without it: that is a pulled cable, and the URL it advertised is dead.
    /// Only a SetupPending boot drops it: that is the one flow whose connect
    /// progress reacquires the address on its own, so anywhere else the screen
    /// would stay on "Connecting" for good.
    /// An address a Wi-Fi join produced is kept through a loss instead,
    /// since a station that drops out comes back with the same one.
    /// Which of the two it is, the overlay asks the way the screens do:
    /// whatever the connect progress would say it is waiting on
    /// is what the address on display came over.
    /// Returns whether the screen changed.
    fn drop_lost_address(&mut self, now: Instant) -> bool {
        let shown = matches!(self.screen, Screen::SetupConnectInfo { ip: Some(_), .. });
        let on_a_cable = matches!(self.link_for(self.setup_ssid()), Link::Cable);
        let pending = self.mode == Mode::SetupPending;
        if !(shown && pending && on_a_cable && self.station_ip.is_none()) {
            self.address_lost_since = None;
            return false;
        }
        let since = *self.address_lost_since.get_or_insert(now);
        if now.duration_since(since) < ADDRESS_LOSS_GRACE {
            return false;
        }
        self.address_lost_since = None;
        self.screen = Screen::SetupConnecting;
        true
    }

    /// Fold a changed snapshot into the displayed address/SSID; returns
    /// whether either changed.
    fn refresh_from_snapshot(&mut self) -> bool {
        let Some(VersionedSnapshot { version, snapshot }) =
            self.env.snapshot_if_changed(self.snapshot_version)
        else {
            return false;
        };
        self.snapshot_version = Some(version);
        let changed =
            self.station_ip != snapshot.station_ipv4 || self.station_ssid != snapshot.station_ssid;
        self.station_ip = snapshot.station_ipv4;
        self.station_ssid = snapshot.station_ssid;
        changed
    }
}

impl SystemOverlay for DeviceInfoOverlay {
    fn layer_config(&self) -> LayerConfig {
        // Bottom, not the fullscreen default of Top: the device-info screens
        // must sit below a firing alarm (Top), the upgrade splash (Top),
        // and the settings tray (Overlay), while still occluding the scene.
        //
        // Nothing here pauses while covered. An alarm above this layer
        // can consume a whole boot connect-info window, since the holds
        // keep running unseen. Deliberate: there is no occlusion signal
        // to act on, and one brief alarm does not justify a suspend path.
        LayerConfig {
            layer: Layer::Bottom,
            ..LayerConfig::fullscreen("bmc-overlay-device-info")
        }
    }

    fn uses_device_info(&self) -> bool {
        true
    }

    fn uses_wifi_setup(&self) -> bool {
        true
    }

    fn covers_scene(&self) -> bool {
        self.wifi.typing()
    }

    fn animation_frame_delay_ms(&self) -> u32 {
        if self.wifi.typing() {
            KEYBOARD_FRAME_DELAY_MS
        } else {
            bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS
        }
    }

    fn uses_platform(&self) -> bool {
        true
    }

    fn on_platform_capabilities(&mut self, caps: PlatformCaps) {
        self.miner = caps.mining;
        self.uplinks = Uplinks {
            wifi: caps.wifi,
            ethernet: caps.ethernet,
        };
        self.wifi.confirm_board(self.uplinks);
        self.dirty = true;
    }

    fn on_platform_product_name(&mut self, name: &str) {
        name.clone_into(&mut self.device_name);
        self.dirty = true;
    }

    fn prewarm(&mut self, renderer: &mut dyn Renderer, _viewport: OverlayViewport, _intl: &Intl) {
        let _ = self.render_state.ensure_icons(renderer);
    }

    fn on_device_state(&mut self, state: DeviceState, boot_flow_delivered: bool) {
        let mode = Mode::from(state);
        let previous = std::mem::replace(&mut self.mode, mode);
        self.dirty = true;
        match mode {
            // A different state is a different flow and replaces the screen,
            // except a restart bmc has already announced.
            Mode::FactoryDefault | Mode::WifiReconfiguration => {
                let same_flow = previous == mode && self.screen.setup_in_progress();
                let awaiting_restart = matches!(
                    self.screen,
                    Screen::SetupFatal {
                        restarting: true,
                        ..
                    }
                );
                if !same_flow && !awaiting_restart {
                    self.screen = Screen::SetupStart;
                    self.wifi.start_flow();
                }
            }
            // A wizard round lands here after its join, whatever mode it ran in,
            // so a flow past the AP continues. The AP and switchover screens are
            // stale once the lifecycle has advanced, so they move to the connect
            // flow, which fills in the uplink address; so does a cold entry.
            // Over a cable that address is already there, and `step` moves the
            // screen on to it before the first frame, so no connect progress
            // describing a join that never happens is ever drawn.
            Mode::SetupPending => {
                if matches!(self.screen, Screen::SetupStart | Screen::SetupSwitching)
                    || !self.screen.setup_in_progress()
                {
                    self.screen = Screen::SetupConnecting;
                }
            }
            // Reconfiguration exits AP mode first, so mid-flow the lifecycle
            // reaches Operational before the final setup event arrives.
            // Only a cold start is therefore still `Hidden` here.
            // The session flag covers a restarted overlay, `Hidden` again,
            // which must not replay a boot sequence the user already dismissed.
            Mode::Operational => {
                if self.screen == Screen::Hidden && !boot_flow_delivered {
                    self.screen = operational_entry(self.post_upgrade, Instant::now());
                }
            }
            Mode::Unknown => {}
        }
    }

    fn on_setup_progress(&mut self, step: SetupStep, wifi_ssid: &str) {
        let now = Instant::now();
        if step != SetupStep::Idle {
            self.wifi.follow_progress();
        }
        // Any real step (re)enters the setup flow, including from a dismissed reconfiguration screen (`Done`).
        // Mirrors the legacy listener, which set the screen unconditionally.
        self.screen = match step {
            SetupStep::Idle => return,
            SetupStep::ConnectingToWifi => {
                self.target_ssid = Some(wifi_ssid.to_owned());
                Screen::SetupConnecting
            }
            // Both leave the join behind: a later screen that names the network
            // would otherwise name one the device gave up on.
            SetupStep::SwitchingUplink => {
                self.target_ssid = None;
                Screen::SetupSwitching
            }
            SetupStep::WifiConnectionSuccess | SetupStep::WifiReconfigSuccess => {
                Screen::SetupConnected { since: now }
            }
            SetupStep::WifiConnectionFailed => {
                let ssid = self.target_ssid.take();
                if self.fails_onto_the_list() {
                    self.wifi.fail_join(FailedJoin {
                        ssid,
                        why: JoinFailure::Failed,
                    });
                    // bmc brings the AP back after it reports the failure.
                    self.wifi.wait_for_ap();
                    Screen::SetupStart
                } else {
                    Screen::SetupError { since: now }
                }
            }
            SetupStep::DeviceSetupSuccess => Screen::SetupCompleted {
                since: now,
                finish: self.finished_where(),
            },
            SetupStep::UnexpectedError { restarting } => Screen::SetupFatal {
                since: now,
                restarting,
            },
        };
        self.dirty = true;
    }

    fn on_access_point(&mut self, ap: Option<&AccessPoint>) {
        self.ap = ap.cloned();
        if self.ap.is_some() {
            self.wifi.ap_back();
            if matches!(self.screen, Screen::SetupError { .. }) {
                self.screen = Screen::SetupStart;
            }
        }
        self.dirty = true;
    }

    /// Put the operational connect-info screen back up, on its usual timer,
    /// or the failure screen when there is no address. When it declines,
    /// `docs/devel/system-overlays/overlays.md` ("IP-report button") has the reasons.
    fn on_report_ip(&mut self) {
        if self.mode != Mode::Operational
            || self.screen.setup_in_progress()
            || matches!(
                self.screen,
                Screen::OpConnecting { .. } | Screen::OpUpgraded { .. }
            )
        {
            tracing::debug!(mode = ?self.mode, screen = ?self.screen, "ignoring report_ip");
            return;
        }
        self.refresh_from_snapshot();
        let now = Instant::now();
        self.screen = match self.station_ip {
            Some(ip) => Screen::OpSuccess { since: now, ip },
            None => Screen::OpFailed { since: now },
        };
        self.dirty = true;
    }

    fn uses_upgrade(&self) -> bool {
        true
    }

    /// A terminal *success* snapshot marks this startup as post-upgrade.
    ///
    /// The runner drains device-info events before applying the snapshot,
    /// whatever order the wire replayed them in, so a post-upgrade boot
    /// already sits on `OpConnecting` and the swap below raises the screen.
    /// The latch is for the other order, where no connect screen exists yet;
    /// `operational_entry` consumes it.
    ///
    /// `remaining` is ignored: this overlay times the screen itself.
    fn on_upgrade_state(&mut self, snapshot: UpgradeSnapshot) {
        if !matches!(snapshot.state, UpgradeState::Succeeded { .. }) {
            return;
        }
        self.post_upgrade = Some(snapshot.kind);
        if matches!(self.screen, Screen::OpConnecting { .. }) {
            self.screen = operational_entry(self.post_upgrade, Instant::now());
            self.dirty = true;
        }
    }

    fn tick(&mut self, now: Instant) -> TickOutcome {
        let probe_changed = self.refresh_from_snapshot();
        let (next, stepped) = step(self.screen, self.mode, now, self.station_ip);
        self.screen = next;
        let screen_changed = stepped | self.drop_lost_address(now);
        let scans = self.wifi.tick_scans(self.scans_on_its_own(), now);
        self.dirty |= scans.changed;
        let visible = self.screen.visible();
        let next_wake = match next_deadline(self.screen, self.mode) {
            Some(NextWake::At(deadline)) => Some(deadline),
            Some(NextWake::Poll) => Some(now + POLL),
            None => None,
        };
        let next_wake = next_wake.into_iter().chain(scans.wake).min();
        let dirty = std::mem::take(&mut self.dirty);
        TickOutcome {
            visible,
            wants_render: visible && (screen_changed || probe_changed || dirty),
            next_wake,
        }
    }

    fn render(
        &mut self,
        r: &mut dyn Renderer,
        viewport: OverlayViewport,
        _device_language: &Intl,
        frame: FrameKind,
    ) -> RenderOutcome {
        // Its own formatter, not `_device_language`: the words follow a tap at once,
        // ahead of the device's answer, and still speak its language once the switch is gone.
        self.localized
            .set(self.chosen.or(self.language).unwrap_or_default());
        if !self.shows_wifi_list() {
            self.wifi.close_over_list();
        }
        if self.wifi.typing() {
            if let Some(outcome) = self.render_keyboard(r, viewport, frame) {
                return outcome;
            }
            // A different tree: its animations start over.
            self.render_state.tree.restart();
            // Its tick asks for the scan the keyboard held back.
            return RenderOutcome {
                next: NextFrame::Rebuild,
                ..self.render_screen(r, viewport, frame)
            };
        }
        self.render_screen(r, viewport, frame)
    }

    fn tree_ui(&mut self) -> Option<&mut TreeUi> {
        Some(&mut self.render_state.tree)
    }

    fn on_language(&mut self, language: Option<Language>) {
        // The device has the last word: a choice it declined snaps the switch back.
        let choice_settled = self.chosen.take().is_some();
        let spoken_changed = std::mem::replace(&mut self.language, language) != language;
        self.dirty |= choice_settled || spoken_changed;
    }

    fn on_languages(&mut self, offered: &[Language]) {
        self.offers_languages = true;
        self.render_state.offer_languages(offered);
        self.dirty = true;
    }

    fn drain_localization_requests(&mut self) -> Vec<LocalizationRequest> {
        self.pending_request.take().into_iter().collect()
    }

    fn on_finish_setup_offered(&mut self) {
        self.on_device.offered();
        self.dirty = true;
    }

    fn on_finish_setup_failed(&mut self) {
        self.dirty |= self.finish_setup_failed();
    }

    fn drain_device_info_requests(&mut self) -> Vec<DeviceInfoRequest> {
        self.on_device.take_requests()
    }

    fn on_wifi_network(&mut self, entry: &WifiScanEntry) {
        self.wifi.add_entry(entry);
    }

    fn on_wifi_scan_done(&mut self) {
        self.dirty |= self.wifi.finish_scan();
    }

    fn on_wifi_scan_failed(&mut self) {
        self.dirty |= self.wifi.fail_scan();
    }

    fn on_wifi_setup_offered(&mut self) {
        self.dirty |= self.wifi.set_protocol_offered();
    }

    fn on_wifi_setup_client(&mut self, joined: bool) {
        self.dirty |= self.wifi.set_client_joined(joined);
    }

    fn drain_wifi_setup_requests(&mut self) -> Vec<WifiSetupRequest> {
        self.wifi.drain_requests()
    }

    /// A declined join goes back to the list it left, with the reason over it.
    fn on_wifi_join_answered(&mut self, ticket: WifiJoinTicket, answer: WifiJoinAnswer) {
        match answer {
            WifiJoinAnswer::Started => {
                let _ = self.wifi.take_pending(ticket);
            }
            WifiJoinAnswer::Declined(declined) => {
                tracing::info!(?declined, "the device declined a Wi-Fi join");
                self.give_up_join(ticket, JoinFailure::Declined(declined));
            }
        }
    }

    fn on_touch(&mut self, event: TouchEvent) {
        if self.touch_route(event) == Some(TouchRoute::Tree) {
            // A render hit-tests every touch pushed since the last one.
            // The switch shows no press, so it waits for the end of the gesture.
            // The list's controls and the settings step's buttons do,
            // so on their screens a landing finger asks for a frame too.
            // The keyboard follows the finger, so it asks for one at every step.
            self.render_state.push_touch(event);
            self.dirty |= match event {
                TouchEvent::Up { .. } | TouchEvent::Cancel => true,
                TouchEvent::Down { .. } => self.shows_wifi_list() || self.shows_skip_button(),
                TouchEvent::Motion { .. } => self.wifi.typing(),
            };
            return;
        }
        if !matches!(event, TouchEvent::Down { .. }) {
            return;
        }
        // Touch acts on the operational flow,
        // and on a failure screen the user can do nothing about.
        // The rest of the setup screens stay: dismissing SetupStart
        // would hide the wizard with the AP still up.
        if self.failure_dismissible() {
            self.screen = Screen::Done;
        } else if matches!(self.screen, Screen::OpUpgraded { .. }) {
            // An interstitial rather than the end of the flow,
            // so skipping it goes on to connect instead of back to the scenes.
            self.screen = Screen::OpConnecting {
                since: Instant::now(),
            };
            self.dirty = true;
        } else if matches!(
            self.screen,
            Screen::OpConnecting { .. } | Screen::OpSuccess { .. } | Screen::OpFailed { .. }
        ) {
            self.screen = Screen::Done;
        }
    }
}

#[cfg(test)]
mod tests;
