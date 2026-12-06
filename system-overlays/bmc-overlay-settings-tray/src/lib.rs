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

//! Swipe-from-top quick-settings overlay: round icon controls (±10 step
//! buttons for brightness and volume, night-mode toggle, hold-to-confirm
//! restart and WiFi reconfigure) plus WiFi station info. Ported from
//! the `settings-stub` widget to a native `bmc-render` `Node` overlay.
//!
//! The surface is fullscreen with a full input region so the tray blocks scene
//! swipes behind it while up. It dismisses via its close button, an upward
//! swipe, or an inactivity timeout.

mod dismiss;
mod fsm;
mod icons;
pub mod ui;

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use bmc_intl::{Intl, format_lazy};
use bmc_render::renderer::Renderer;
use bmc_system_overlay::{
    Anchor, FrameKind, InputRegion, Layer, LayerConfig, Layering, NextFrame, OverlayFrame,
    OverlayViewport, PlatformCaps, RenderOutcome, RestartDeclined, SURFACE_LAYERING, ScreenEdge,
    SettingsRequest, SnapshotVersion, SystemOverlay, TickOutcome, TouchEvent, TreeUi,
    VersionedSnapshot,
};

use crate::dismiss::Pt;
use crate::fsm::{ButtonState, FsmAction, RestartAction, RestartState};
use crate::ui::{Panel, WifiView};

/// Idle wake cadence for re-reading the connectivity snapshot while up.
const NETWORK_REFRESH: Duration = Duration::from_secs(2);

/// Idle period after which the tray auto-dismisses.
const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(15);

/// After a ± step tap, incoming events for that setting stay dropped for this
/// settle window (extended per tap) so a late in-flight echo of our own write
/// cannot snap the value back and steal the base of the next tap. External
/// changes landing inside the window are lost until the next broadcast —
/// accepted.
const STEP_ECHO_SETTLE: Duration = Duration::from_millis(300);

/// Least time between two brightness requests from a drag.
/// bmc saves the config file to flash on every one, and a finger resting
/// on a stop boundary would otherwise send one per frame;
/// the value itself still follows the finger every frame.
/// Kept under [`STEP_ECHO_SETTLE`], so the echo of a held-back request
/// still lands inside its window.
const BRIGHTNESS_SEND_INTERVAL: Duration = Duration::from_millis(150);

/// One frame apart at the animation cadence, for spacing events in tests.
#[cfg(test)]
const FRAME: Duration =
    Duration::from_millis(bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS as u64);

/// Injected connectivity source for testing.
trait Env {
    /// Latest snapshot and its version when the content changed since `seen`
    /// (`None` = nothing seen yet); `None` — with no allocation — otherwise.
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot>;
}

struct OsEnv;
impl Env for OsEnv {
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
        bmc_system_overlay::snapshot_if_changed(seen)
    }
}

/// No prober: `OsEnv` spawns the real one on first read, and a test ticking
/// against it folds the machine's own address in about a second later.
#[cfg(test)]
struct NoNetworkEnv;
#[cfg(test)]
impl Env for NoNetworkEnv {
    fn snapshot_if_changed(&self, _seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
        None
    }
}

#[cfg(test)]
fn english() -> Intl {
    bmc_intl::formatter(bmc_intl::Language::default())
}

/// The active touch's start point and latest position, for the dismiss
/// classifier (`start`→`end` on finger-up).
#[derive(Debug, Clone, Copy)]
struct TouchTrack {
    start: Pt,
    latest: Pt,
}

/// Duration of the reveal/dismiss slide ramp.
const SLIDE_MS: u64 = 180;

/// State of the panel's slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SlidePhase {
    /// No ramp active; the panel is settled (or was never revealed).
    #[default]
    Idle,
    /// Reveal armed; the panel holds off-screen until the first frame of the
    /// reveal is presented, which anchors the ramp clock. Anchoring at the
    /// trigger instead would let the first frame's paint cost consume the
    /// front of the ease-out ramp.
    RevealPending,
    Revealing {
        since: Instant,
    },
    /// The reveal ramp has elapsed but the settled frame (offset `0`) has not
    /// been presented yet. The ramp only presents frames while a tick observes
    /// it mid-flight, so a loop stall spanning the ramp end would otherwise
    /// freeze the panel at the last presented offset.
    RevealSettling,
    /// Dismiss armed; the panel holds the settled position until the first
    /// frame of the dismiss is presented, which anchors the ramp clock.
    DismissPending,
    Dismissing {
        since: Instant,
    },
}

/// Pure eased vertical slide for the panel band: the panel translates from
/// off-screen (`-height`) to settled (`0`) on reveal and back on dismiss.
#[derive(Debug, Clone, Copy, Default)]
struct Slide {
    phase: SlidePhase,
}

impl Slide {
    fn start_reveal(&mut self) {
        self.phase = SlidePhase::RevealPending;
    }

    fn start_dismiss(&mut self) {
        self.phase = SlidePhase::DismissPending;
    }

    /// Whether a dismiss has been started (pending, mid-ramp, or completed).
    fn is_dismissing(&self) -> bool {
        matches!(
            self.phase,
            SlidePhase::DismissPending | SlidePhase::Dismissing { .. }
        )
    }

    /// Input is accepted only while the panel is fully settled.
    fn accepts_input(&self) -> bool {
        matches!(self.phase, SlidePhase::Idle)
    }

    /// Anchor a pending ramp at the moment its first frame was presented.
    /// No-op in every other phase, so late or duplicate present notifications
    /// cannot restart a running ramp.
    fn anchor(&mut self, now: Instant) {
        match self.phase {
            SlidePhase::RevealPending => self.phase = SlidePhase::Revealing { since: now },
            SlidePhase::DismissPending => self.phase = SlidePhase::Dismissing { since: now },
            SlidePhase::Idle
            | SlidePhase::Revealing { .. }
            | SlidePhase::RevealSettling
            | SlidePhase::Dismissing { .. } => {}
        }
    }

    /// Advance the time-driven transition: a reveal ramp that has elapsed moves
    /// to `RevealSettling` until the settled frame is presented.
    fn advance(&mut self, now: Instant) {
        if let SlidePhase::Revealing { since } = self.phase
            && Self::progress(since, now) >= 1.0
        {
            self.phase = SlidePhase::RevealSettling;
        }
    }

    /// Whether the reveal ramp elapsed without the settled frame having been
    /// presented; keeps the tray requesting a render for that one final frame.
    fn needs_settle_frame(&self) -> bool {
        matches!(self.phase, SlidePhase::RevealSettling)
    }

    /// The settled frame was presented; the reveal is done.
    fn mark_settled(&mut self) {
        if matches!(self.phase, SlidePhase::RevealSettling) {
            self.phase = SlidePhase::Idle;
        }
    }

    /// Whether this is a clean slide or settle frame that can reuse attached content.
    fn reuses_content(&self, now: Instant, content_dirty: bool) -> bool {
        (self.animating(now) || self.needs_settle_frame()) && !content_dirty
    }

    /// Eased progress (0→1) of the active ramp at `now`. `ease-out` cubic so the
    /// panel decelerates as it settles.
    fn progress(start: Instant, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(start).as_millis();
        #[expect(
            clippy::cast_precision_loss,
            reason = "slide elapsed/duration are small millisecond counts"
        )]
        let linear = (elapsed as f32 / SLIDE_MS as f32).clamp(0.0, 1.0);
        let inv = 1.0 - linear;
        1.0 - inv * inv * inv
    }

    /// Vertical offset (px) of the panel band at `now`, given the panel
    /// `height`. `0` once settled (or when no slide is active).
    fn offset(&self, now: Instant, height: f32) -> f32 {
        match self.phase {
            SlidePhase::RevealPending => -height,
            SlidePhase::Revealing { since } => -height * (1.0 - Self::progress(since, now)),
            SlidePhase::Dismissing { since } => -height * Self::progress(since, now),
            SlidePhase::DismissPending | SlidePhase::RevealSettling | SlidePhase::Idle => 0.0,
        }
    }

    /// Whether a ramp is still in progress at `now`.
    fn animating(&self, now: Instant) -> bool {
        match self.phase {
            SlidePhase::Revealing { since } | SlidePhase::Dismissing { since } => {
                Self::progress(since, now) < 1.0
            }
            SlidePhase::RevealPending | SlidePhase::DismissPending => true,
            SlidePhase::RevealSettling | SlidePhase::Idle => false,
        }
    }

    /// Whether a dismiss ramp has fully completed at `now`.
    fn dismiss_done(&self, now: Instant) -> bool {
        match self.phase {
            SlidePhase::Dismissing { since } => Self::progress(since, now) >= 1.0,
            SlidePhase::Revealing { .. }
            | SlidePhase::RevealPending
            | SlidePhase::RevealSettling
            | SlidePhase::DismissPending
            | SlidePhase::Idle => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NightModeView {
    pub active: bool,
    /// "HH:MM" boundary of the current state; `None` while night mode is
    /// disabled.
    pub until: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent per-control visibility flags mirroring the capability bits"
)]
pub struct SettingsTrayView {
    pub brightness: u8,
    pub show_brightness: bool,
    pub volume: u8,
    pub show_volume: bool,
    pub night_mode: Option<NightModeView>,
    pub show_restart: bool,
    /// The hold action in progress, pending or just failed; `None` at rest.
    pub status: Option<ui::Status>,
    pub hostname: Option<String>,
    pub ip: Option<String>,
    pub wifi_signal: Option<i32>,
    pub ssid: Option<String>,
    pub setup_ssid: Option<String>,
    pub cable: Cable,
    pub wifi_button: bool,
    /// Forced pressed key for gallery injection; the runtime leaves this
    /// `None` and derives the pressed key from the tree's touch state.
    pub pressed_key: Option<String>,
}

impl SettingsTrayView {
    /// Every control shown, nothing held, no network yet.
    #[must_use]
    pub fn resting() -> Self {
        Self {
            brightness: 50,
            show_brightness: true,
            volume: 50,
            show_volume: true,
            night_mode: Some(NightModeView {
                active: false,
                until: None,
            }),
            show_restart: true,
            status: None,
            hostname: None,
            ip: None,
            wifi_signal: None,
            ssid: None,
            setup_ssid: None,
            cable: Cable::default(),
            wifi_button: true,
            pressed_key: None,
        }
    }

    /// Show the controls the compositor's capabilities allow.
    /// `None` is a v1 compositor, which sends none: brightness only.
    /// Every v2 control is hidden there,
    /// since its requests would be protocol violations and its events never arrive,
    /// and so is the WiFi button: v1 cannot say whether the board supports it.
    #[must_use]
    pub fn with_caps(mut self, caps: Option<bmc_system_overlay::SettingsCaps>) -> Self {
        if let Some(caps) = caps {
            self.show_brightness = caps.brightness;
            self.show_volume = caps.sound;
            self.wifi_button = caps.wifi_setup;
        } else {
            self.show_volume = false;
            self.night_mode = None;
            self.show_restart = false;
            self.wifi_button = false;
        }
        self
    }
}

/// The cable, as the connection line weighs it against a running setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cable {
    pub carries_uplink: bool,
    /// Whether the cable takes the setup AP down, as the platform's hotplug does.
    pub parks_setup_ap: bool,
}

impl Default for Cable {
    /// No cable, and one that would park the AP,
    /// until the platform says otherwise.
    fn default() -> Self {
        Self {
            carries_uplink: false,
            parks_setup_ap: true,
        }
    }
}

impl Cable {
    /// Whether the cable takes the line from a running setup:
    /// only one that parks the setup AP does.
    fn hides_setup(self) -> bool {
        self.carries_uplink && self.parks_setup_ap
    }
}

/// What the connection line shows: the setup AP unless the cable hides it,
/// then the cable while it carries the uplink, then the station.
fn wifi_view(view: &SettingsTrayView) -> WifiView<'_> {
    if view.cable.hides_setup() {
        WifiView::Cable
    } else if let Some(ssid) = view.setup_ssid.as_deref() {
        WifiView::Setup { ap_ssid: ssid }
    } else if view.cable.carries_uplink {
        WifiView::Cable
    } else {
        WifiView::Idle
    }
}

#[expect(missing_debug_implementations, reason = "TreeUi is not Debug")]
pub struct SettingsTrayRenderState {
    tree: TreeUi,
    icons: Option<icons::TrayIcons>,
}

impl SettingsTrayRenderState {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            tree: TreeUi::new(now),
            icons: None,
        }
    }
}

/// Direction of a ± step tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SettingsTrayRenderOutput {
    pub brightness_step: Option<Step>,
    /// Where along the brightness slider the finger is, while it is down.
    pub brightness_drag: Option<f32>,
    pub volume_step: Option<Step>,
    pub night_mode_tapped: bool,
    pub close_tapped: bool,
    /// The pressed key sampled after this frame's event processing differs
    /// from the one the tree was built with — the overlay must repaint so
    /// press/release inversion shows (no FSM polls the step buttons).
    pub pressed_changed: bool,
    pub outcome: RenderOutcome,
}

/// Step size for the ± volume/brightness buttons, matching the stable tray.
const STEP: u8 = 10;

fn step_value(current: u8, step: Step, min: u8, max: u8) -> u8 {
    match step {
        Step::Up => current.saturating_add(STEP).min(max),
        Step::Down => current.saturating_sub(STEP).max(min),
    }
}

#[expect(missing_debug_implementations, reason = "TreeUi is not Debug")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a distinct single-bit latch with no natural enum pairing"
)]
pub struct SettingsTrayOverlay {
    brightness: u8,
    /// End of the post-tap brightness echo settle window.
    brightness_settle_until: Option<Instant>,
    /// A brightness taken locally that bmc has not been asked for yet.
    brightness_unsent: Option<u8>,
    /// When the next brightness request may go out; see [`BRIGHTNESS_SEND_INTERVAL`].
    brightness_next_send: Instant,
    volume: u8,
    /// End of the post-tap volume echo settle window.
    volume_settle_until: Option<Instant>,
    /// Latest night-mode state from the `night_mode` event. No local prediction.
    night_active: bool,
    /// "HH:MM" boundary from the `night_mode` event; `None` while night mode
    /// is disabled or not yet reported.
    night_until: Option<String>,
    hostname: Option<String>,
    ip: Option<String>,
    wifi_signal: Option<i32>,
    ssid: Option<String>,
    cable: Cable,
    /// Version of the last connectivity snapshot folded into the fields
    /// above (`None` = none yet); lets `refresh_network` skip unchanged reads.
    snapshot_version: Option<SnapshotVersion>,
    /// WiFi setup-AP SSID from `on_wifi_ap` (`None` = not in setup mode).
    setup_ssid: Option<String>,

    button: ButtonState,

    restart: RestartState,
    /// Reason from the last declined restart, shown in place
    /// of the generic message while the restart FSM surfaces one.
    declined_reason: Option<RestartDeclined>,

    render_state: SettingsTrayRenderState,

    touch_track: Option<TouchTrack>,
    last_interaction: Instant,

    dismissing: bool,
    content_dirty: bool,
    /// State changed during a render pass's read-back. Converted into
    /// `content_dirty` at the start of the next tick — setting `content_dirty`
    /// directly would be consumed by the host right after the stale paint the
    /// read-back came from, leaving the old frame with no repaint to follow.
    repaint_queued: bool,
    slide: Slide,

    /// Capability set from the compositor. `None` until the first (v2-only)
    /// capabilities event — and forever against a v1 compositor, which is the
    /// centralized v1-fallback signal: hide every v2 control.
    caps: Option<bmc_system_overlay::SettingsCaps>,

    pending_requests: Vec<SettingsRequest>,

    env: Box<dyn Env>,
}

impl Default for SettingsTrayOverlay {
    fn default() -> Self {
        Self::new(bmc_net_observe::hostname(), Instant::now())
    }
}

impl SettingsTrayOverlay {
    fn new(hostname: Option<String>, now: Instant) -> Self {
        Self {
            brightness: 50,
            brightness_settle_until: None,
            brightness_unsent: None,
            brightness_next_send: now,
            volume: 50,
            volume_settle_until: None,
            night_active: false,
            night_until: None,
            hostname,
            ip: None,
            wifi_signal: None,
            ssid: None,
            cable: Cable::default(),
            snapshot_version: None,
            setup_ssid: None,
            button: ButtonState::default(),
            restart: RestartState::default(),
            declined_reason: None,
            render_state: SettingsTrayRenderState::new(now),
            touch_track: None,
            last_interaction: now,
            dismissing: false,
            content_dirty: true,
            repaint_queued: false,
            slide: Slide::default(),
            caps: None,
            pending_requests: Vec::new(),
            env: Box::new(OsEnv),
        }
    }

    #[must_use]
    fn view(&self, now: Instant, intl: &Intl) -> SettingsTrayView {
        let mut view = SettingsTrayView::resting();
        view.brightness = self.brightness;
        view.volume = self.volume;
        view.night_mode = Some(NightModeView {
            active: self.night_active,
            until: self.night_until.clone(),
        });
        view.status = self.status(now, intl);
        view.hostname.clone_from(&self.hostname);
        view.ip.clone_from(&self.ip);
        view.wifi_signal = self.wifi_signal;
        view.ssid.clone_from(&self.ssid);
        view.setup_ssid.clone_from(&self.setup_ssid);
        view.cable = self.cable;
        view.with_caps(self.caps)
    }
}

impl SettingsTrayOverlay {
    /// Fold a changed connectivity snapshot into the view fields and set
    /// `content_dirty`. The version gate makes the unchanged case free of
    /// allocations, so this is safe to run on every ~30 Hz animation tick; no
    /// change yet (prober has not published) keeps the current placeholders.
    fn refresh_network(&mut self) {
        let Some(VersionedSnapshot { version, snapshot }) =
            self.env.snapshot_if_changed(self.snapshot_version)
        else {
            return;
        };
        self.snapshot_version = Some(version);
        let ip = snapshot.ipv4.as_ref().map(Ipv4Addr::to_string);
        let signal_band_changed =
            ui::signal_band(snapshot.wifi_signal_dbm) != ui::signal_band(self.wifi_signal);
        let content_changed = ip != self.ip
            || snapshot.station_ssid != self.ssid
            || signal_band_changed
            || snapshot.cable_uplink != self.cable.carries_uplink;
        self.ip = ip;
        self.wifi_signal = snapshot.wifi_signal_dbm;
        self.ssid = snapshot.station_ssid;
        self.cable.carries_uplink = snapshot.cable_uplink;
        self.content_dirty |= content_changed;
    }

    /// The action the notice reports on, and its phase.
    /// Restart wins a tie, which the input model keeps unreachable:
    /// one key is pressed at a time, and the notice strips every other button's key besides.
    fn notice(&self, now: Instant) -> Option<(ui::Action, ui::Phase)> {
        self.restart
            .phase(now)
            .map(|phase| (ui::Action::Restart, phase))
            .or_else(|| {
                self.button
                    .phase(now)
                    .map(|phase| (ui::Action::WifiReconfig, phase))
            })
    }

    /// The notice as the tray draws it, a failed restart's reason worded in `intl`'s language.
    fn status(&self, now: Instant, intl: &Intl) -> Option<ui::Status> {
        self.notice(now).map(|(action, phase)| ui::Status {
            action,
            phase,
            reason: (action == ui::Action::Restart && matches!(phase, ui::Phase::Failed))
                .then(|| self.declined_sentence(intl))
                .flatten(),
        })
    }

    /// The decline's sentence in `intl`'s language, or `None` for a reason the tray has no words for.
    fn declined_sentence(&self, intl: &Intl) -> Option<String> {
        match self.declined_reason.as_ref()? {
            RestartDeclined::Reason(reason) => Some(format_lazy(intl, &reason.sentence())),
            RestartDeclined::Worded(sentence) => Some(sentence.clone()),
            RestartDeclined::Unknown => None,
        }
    }

    /// Advance both hold FSMs from the tree's press state and queue the
    /// request each one confirms.
    fn advance_buttons(&mut self, now: Instant) {
        let reconfig_pressed = self.render_state.tree.is_pressed(ui::WIFI_RECONFIG_KEY);
        let prev = self.button;
        if self.button.tick(reconfig_pressed, now) == FsmAction::SendReconfigure {
            self.pending_requests.push(SettingsRequest::ReconfigureWifi);
        }
        if self.button != prev {
            self.content_dirty = true;
        }

        let restart_pressed = self.render_state.tree.is_pressed(ui::RESTART_KEY);
        let prev_restart = self.restart;
        if self.restart.tick(restart_pressed, now) == RestartAction::SendRestart {
            self.pending_requests.push(SettingsRequest::Restart);
        }
        if self.restart != prev_restart {
            self.content_dirty = true;
        }
        if !self.restart.shows_message() {
            self.declined_reason = None;
        }
    }

    /// Whether an incoming volume event must be dropped: a recent step tap's
    /// settle window is still open.
    fn volume_echo_blocked(&self, now: Instant) -> bool {
        self.volume_settle_until.is_some_and(|t| now < t)
    }

    /// Whether an incoming brightness event must be dropped: a recent step
    /// tap's settle window is still open.
    fn brightness_echo_blocked(&self, now: Instant) -> bool {
        self.brightness_settle_until.is_some_and(|t| now < t)
    }

    /// [`SystemOverlay::on_volume`] with an explicit `now`, so tests drive
    /// the settle window deterministically.
    fn on_volume_at(&mut self, value: u8, now: Instant) {
        if self.volume_echo_blocked(now) {
            return;
        }
        if value != self.volume {
            self.volume = value;
            self.content_dirty = true;
        }
    }

    /// [`SystemOverlay::on_brightness`] with an explicit `now`, so tests
    /// drive the settle window deterministically.
    fn on_brightness_at(&mut self, value: u8, now: Instant) {
        if self.brightness_echo_blocked(now) {
            return;
        }
        if value != self.brightness {
            self.brightness = value;
            self.content_dirty = true;
        }
    }

    /// [`SystemOverlay::on_touch`] with an explicit `now`, so tests drive the
    /// inactivity timer on one injected timeline.
    fn on_touch_at(&mut self, event: TouchEvent, now: Instant) {
        // Whatever stop the finger left the slider on goes out with it.
        if matches!(event, TouchEvent::Up { .. } | TouchEvent::Cancel) {
            self.send_brightness(now);
        }
        if !self.slide.accepts_input() {
            return;
        }
        if matches!(event, TouchEvent::Up { .. })
            && self
                .touch_track
                .is_some_and(|track| dismiss::classify(track.start, track.latest))
        {
            self.begin_dismiss();
            return;
        }
        self.render_state.tree.push_touch(event);
        self.last_interaction = now;
        // Force a render so the interaction state processes the queued event and
        // runs its hit-test; without a paint frame the controls never see
        // the touch (the dismiss path below works off raw deltas, not hit-tests).
        self.content_dirty = true;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "surface-local logical coordinates fit f32 comfortably"
        )]
        match event {
            TouchEvent::Down { x, y, .. } => {
                let pt = Pt {
                    x: x as f32,
                    y: y as f32,
                };
                self.touch_track = Some(TouchTrack {
                    start: pt,
                    latest: pt,
                });
            }
            TouchEvent::Motion { x, y, .. } => {
                if let Some(track) = self.touch_track.as_mut() {
                    track.latest = Pt {
                        x: x as f32,
                        y: y as f32,
                    };
                }
            }
            TouchEvent::Up { .. } | TouchEvent::Cancel => {
                self.touch_track = None;
            }
        }
    }

    /// Take `value` as the brightness now and hold the echo off
    /// until the write comes back; the request itself waits for [`Self::send_brightness`].
    fn take_brightness(&mut self, value: u8, now: Instant) {
        self.brightness = value;
        self.repaint_queued = true;
        self.brightness_settle_until = Some(now + STEP_ECHO_SETTLE);
        self.brightness_unsent = Some(value);
    }

    /// Ask bmc for the brightness taken since the last request, if any.
    fn send_brightness(&mut self, now: Instant) {
        let Some(value) = self.brightness_unsent.take() else {
            return;
        };
        self.pending_requests
            .push(SettingsRequest::SetBrightness(value));
        self.brightness_next_send = now + BRIGHTNESS_SEND_INTERVAL;
        self.brightness_settle_until = Some(now + STEP_ECHO_SETTLE);
    }

    /// [`Self::send_brightness`] once the throttle allows. A still finger
    /// raises no event, so `tick` calls this too and wakes for it.
    fn send_brightness_when_due(&mut self, now: Instant) {
        if now >= self.brightness_next_send {
            self.send_brightness(now);
        }
    }

    /// Apply a frame's interaction read-back to overlay state and queue the
    /// resulting requests.
    fn apply_render_output(&mut self, output: SettingsTrayRenderOutput, now: Instant) {
        if let Some(step) = output.brightness_step {
            let b = step_value(self.brightness, step, ui::MIN_BRIGHTNESS, 100);
            self.take_brightness(b, now);
            self.send_brightness(now);
        }
        // A held finger reports a position every frame; only a new stop is
        // taken, and the request for it is throttled.
        if let Some(fraction) = output.brightness_drag {
            let b = ui::brightness_from_fraction(fraction);
            if b != self.brightness {
                self.take_brightness(b, now);
                self.send_brightness_when_due(now);
            }
        }
        if let Some(step) = output.volume_step {
            let v = step_value(self.volume, step, 0, 100);
            self.volume = v;
            self.repaint_queued = true;
            self.pending_requests.push(SettingsRequest::SetVolume(v));
            self.volume_settle_until = Some(now + STEP_ECHO_SETTLE);
        }
        if output.night_mode_tapped {
            self.pending_requests.push(SettingsRequest::ToggleNightMode);
        }
        if output.close_tapped {
            self.begin_dismiss();
        }
        if output.pressed_changed && self.slide.accepts_input() {
            self.repaint_queued = true;
        }
    }

    /// Arm the dismiss ramp and freeze interaction state before its first frame.
    fn begin_dismiss(&mut self) {
        if self.slide.is_dismissing() {
            return;
        }
        self.dismissing = true;
        self.slide.start_dismiss();
        self.render_state.tree.cancel_touch();
        self.touch_track = None;
        self.repaint_queued = false;
        // The FSMs stop advancing for the slide-out, so a hold can no longer complete.
        if matches!(self.button, ButtonState::Holding { .. }) {
            self.button = ButtonState::default();
            self.content_dirty = true;
        }
        if matches!(self.restart, RestartState::Holding { .. }) {
            self.restart = RestartState::default();
            self.content_dirty = true;
        }
    }

    /// When a hold FSM next changes on its own: a hold completing,
    /// a request timing out, or a failure message clearing.
    fn next_fsm_edge(&self) -> Option<Instant> {
        [self.button.next_edge(), self.restart.next_edge()]
            .into_iter()
            .flatten()
            .min()
    }
}

impl SystemOverlay for SettingsTrayOverlay {
    fn layer_config(&self) -> LayerConfig {
        // Built explicitly (not via LayerConfig::fullscreen, which sets
        // Layer::Top): the tray needs Layer::Overlay, the rank reserved for it,
        // and a full input region so a tap below the panel is delivered here.
        LayerConfig {
            layer: Layer::Overlay,
            anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
            size: (0, 0),
            margin_top: 0,
            margin_right: 0,
            margin_bottom: 0,
            margin_left: 0,
            exclusive_zone: 0,
            namespace: "bmc-settings-tray".to_owned(),
            input: InputRegion::Full,
        }
    }

    fn screen_edge(&self) -> Option<ScreenEdge> {
        Some(ScreenEdge::Top)
    }

    fn uses_settings(&self) -> bool {
        true
    }

    fn uses_platform(&self) -> bool {
        true
    }

    fn on_platform_capabilities(&mut self, caps: PlatformCaps) {
        if self.cable.parks_setup_ap != caps.cable_parks_setup_ap {
            self.cable.parks_setup_ap = caps.cable_parks_setup_ap;
            self.content_dirty = true;
        }
    }

    fn on_reveal(&mut self) {
        let now = Instant::now();
        if self.button != ButtonState::default()
            || self.restart != RestartState::default()
            || self.declined_reason.is_some()
        {
            self.content_dirty = true;
        }
        self.button = ButtonState::default();
        self.restart = RestartState::default();
        self.declined_reason = None;
        self.touch_track = None;
        self.dismissing = false;
        self.last_interaction = now;
        self.slide.start_reveal();
    }

    fn on_capabilities(&mut self, caps: bmc_system_overlay::SettingsCaps) {
        if self.caps != Some(caps) {
            self.caps = Some(caps);
            self.content_dirty = true;
        }
    }

    fn on_brightness(&mut self, value: u8) {
        self.on_brightness_at(value, Instant::now());
    }

    fn on_volume(&mut self, value: u8) {
        self.on_volume_at(value, Instant::now());
    }

    fn on_night_mode(&mut self, active: bool, until: Option<&str>) {
        if active != self.night_active || until != self.night_until.as_deref() {
            self.night_active = active;
            self.night_until = until.map(str::to_owned);
            self.content_dirty = true;
        }
    }

    fn on_restart_declined(&mut self, reason: RestartDeclined) {
        self.declined_reason = Some(reason);
        self.restart.on_declined(Instant::now());
        self.content_dirty = true;
    }

    fn on_wifi_ap(&mut self, ssid: Option<&str>) {
        // An empty SSID means setup is inactive; treat it as `None` so the setup
        // view shows only for a real AP, independent of upstream filtering.
        let ssid = ssid.filter(|s| !s.is_empty());
        self.setup_ssid = ssid.map(str::to_owned);
        self.button.on_wifi_ap(ssid.is_some());
        self.content_dirty = true;
    }

    fn on_touch(&mut self, event: TouchEvent) {
        self.on_touch_at(event, Instant::now());
    }

    fn tick(&mut self, now: Instant) -> TickOutcome {
        self.refresh_network();
        self.send_brightness_when_due(now);
        // Read-back changes queue here instead of setting content_dirty
        // directly: the host consumes content_dirty right after the paint the
        // read-back came from, which was built before the change.
        if std::mem::take(&mut self.repaint_queued) {
            self.content_dirty = true;
        }
        let was_dirty = self.content_dirty;
        if self.slide.accepts_input() {
            self.advance_buttons(now);
        }

        // A stationary finger emits no wl_touch events, so on_touch cannot
        // refresh the activity timer; treat any in-progress touch as activity
        // so the tray never dismisses out from under a held finger. The
        // timeout counts from finger-up.
        // A notice still waiting for its outcome counts too, mainly so the user sees
        // a failure: closing mid-wait would hide it, and reopening resets the button.
        // The timeout then counts from the notice clearing.
        if self.touch_track.is_some() || self.notice(now).is_some() {
            self.last_interaction = now;
        } else if now.duration_since(self.last_interaction) >= INACTIVITY_TIMEOUT {
            self.begin_dismiss();
        }
        // Report not-visible only once the panel has fully slid off, keeping
        // the surface mapped for the duration of the animation.
        self.slide.advance(now);

        let sliding = self.slide.animating(now);
        let visible = !(self.dismissing && self.slide.dismiss_done(now));
        let wants_render = visible
            && (was_dirty || self.content_dirty || sliding || self.slide.needs_settle_frame());
        // The slide moves the surface rather than the tree,
        // so it asks for its frames here, at the cadence tree animations run at.
        let slide_frame =
            sliding.then(|| now + Duration::from_millis(self.animation_frame_delay_ms().into()));
        // The FSMs advance only while the panel takes input, so only then are their edges a wake.
        let fsm_edge = self
            .slide
            .accepts_input()
            .then(|| self.next_fsm_edge())
            .flatten();
        let next_wake = visible.then(|| {
            [slide_frame, fsm_edge]
                .into_iter()
                .flatten()
                .fold(now + NETWORK_REFRESH, Instant::min)
        });
        // A stop the throttle held back goes out on the tick it comes due,
        // and a still finger raises nothing to bring that tick sooner.
        let next_wake = next_wake.map(|wake| match self.brightness_unsent {
            Some(_) => wake.min(self.brightness_next_send),
            None => wake,
        });
        TickOutcome {
            visible,
            wants_render,
            next_wake,
        }
    }

    fn prewarm(&mut self, renderer: &mut dyn Renderer, viewport: OverlayViewport, intl: &Intl) {
        // One full off-screen render at host startup, so the first screen-edge
        // reveal does not stall mid-swipe paying these one-time costs: the
        // Wi-Fi SVG icon compile/upload, rasterizing the panel's text into the
        // shared glyph atlas, and the first tree layout. `render_settings_tray`
        // registers the icons on its first line, so this single pass warms all
        // three; the painted pixels are discarded (the host exports no prewarm
        // buffer).
        let now = Instant::now();
        let mut view = self.view(now, intl);
        view.show_volume = true;
        view.wifi_button = true;
        view.night_mode = Some(NightModeView {
            active: false,
            until: Some("06:30".to_owned()),
        });
        view.show_restart = true;
        let _ = render_settings_tray(
            renderer,
            viewport,
            &mut self.render_state,
            &view,
            intl,
            OverlayFrame {
                kind: FrameKind::Fresh,
                // Off the layer: the tray stays hidden after prewarm,
                // and no hide follows to free a layer this pass would capture.
                layering: Layering::Unlayered,
                now,
            },
        );
    }

    fn render(
        &mut self,
        renderer: &mut dyn Renderer,
        viewport: OverlayViewport,
        intl: &Intl,
        frame: FrameKind,
    ) -> RenderOutcome {
        let now = Instant::now();
        let view = self.view(now, intl);
        let output = render_settings_tray(
            renderer,
            viewport,
            &mut self.render_state,
            &view,
            intl,
            OverlayFrame {
                kind: frame,
                layering: SURFACE_LAYERING,
                now,
            },
        );
        self.apply_render_output(output, now);
        if self.repaint_queued {
            RenderOutcome {
                next: NextFrame::Rebuild,
                ..output.outcome
            }
        } else {
            output.outcome
        }
    }

    fn tree_ui(&mut self) -> Option<&mut TreeUi> {
        Some(&mut self.render_state.tree)
    }

    fn drain_settings_requests(&mut self) -> Vec<SettingsRequest> {
        std::mem::take(&mut self.pending_requests)
    }

    /// Retract when a modal full-screen overlay (a firing alarm, startup) takes
    /// the screen, so the tray never sits on top of it. Generic: the compositor
    /// derives this from any full-screen preempting overlay, so the tray does
    /// not bind — and does not need to know about — each such feature's
    /// protocol. `active == false` (the overlay cleared) needs no action; the
    /// user reopens the tray by pulling it down again.
    fn on_preempted(&mut self, active: bool) {
        if active {
            self.begin_dismiss();
        }
    }

    fn can_reuse_content(&self, now: Instant) -> bool {
        self.slide.reuses_content(now, self.content_dirty)
    }

    /// The tray fills the surface, so the slide travels the surface height.
    fn layer_shell_offset(&self, now: Instant, viewport: OverlayViewport) -> Option<f32> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "surface height is well within f32 mantissa precision"
        )]
        Some(self.slide.offset(now, viewport.height as f32))
    }

    fn on_frame_submitted(&mut self, now: Instant) {
        self.slide.anchor(now);
        // A frame submitted while settling presented the settled offset, so the reveal is done.
        // `anchor` and `mark_settled` act on disjoint phases, so their order is irrelevant.
        self.slide.mark_settled();
    }

    fn take_content_dirty(&mut self) -> bool {
        std::mem::take(&mut self.content_dirty)
    }

    fn content_dirty(&self) -> bool {
        self.content_dirty
    }

    fn mark_content_dirty(&mut self) {
        self.content_dirty = true;
    }
}

const PRESSABLE: [&str; 7] = [
    ui::VOLUME_DOWN_KEY,
    ui::VOLUME_UP_KEY,
    ui::BRIGHTNESS_DOWN_KEY,
    ui::BRIGHTNESS_UP_KEY,
    ui::NIGHT_MODE_KEY,
    ui::RESTART_KEY,
    ui::WIFI_RECONFIG_KEY,
];

/// The tree a tray at `viewport` draws for `view`, with `pressed` shown held down.
fn tray_tree(
    view: &SettingsTrayView,
    viewport: OverlayViewport,
    icons: icons::TrayIcons,
    intl: &Intl,
    pressed: Option<&str>,
) -> bmc_render::tree::Node {
    let controls = ui::Controls {
        brightness: view.show_brightness.then_some(view.brightness),
        volume: view.show_volume.then_some(view.volume),
        night_mode: view.night_mode.as_ref().map(|n| ui::NightMode {
            active: n.active,
            until: n.until.as_deref(),
        }),
        restart: view.show_restart,
        pressed,
    };
    ui::build_tree(
        intl,
        view.hostname.as_deref(),
        view.ip.as_deref(),
        view.wifi_signal,
        view.ssid.as_deref(),
        icons.wifi,
        Panel {
            shape: viewport.shape,
            width: viewport.width,
            height: viewport.height,
            wifi_button: view.wifi_button,
        },
        wifi_view(view),
        icons.controls,
        controls,
        view.status.as_ref(),
    )
}

pub fn render_settings_tray(
    renderer: &mut dyn Renderer,
    viewport: OverlayViewport,
    state: &mut SettingsTrayRenderState,
    view: &SettingsTrayView,
    intl: &Intl,
    frame: OverlayFrame,
) -> SettingsTrayRenderOutput {
    let icons = *state
        .icons
        .get_or_insert_with(|| icons::register_icons(renderer));

    // Sampled before the render: the tree the render lays out was built from
    // this state, so it is the baseline `pressed_changed` compares against.
    let pressed_derived = PRESSABLE.iter().copied().find(|k| state.tree.is_pressed(k));
    let pressed = view.pressed_key.as_deref().or(pressed_derived);

    let build = || tray_tree(view, viewport, icons, intl, pressed);

    let tree_frame = match state
        .tree
        .render(frame, viewport.size(), renderer, intl, build)
    {
        Ok(tree_frame) => tree_frame,
        Err(err) => {
            tracing::error!("settings-tray tree render failed: {err}");
            return SettingsTrayRenderOutput::default();
        }
    };
    let result = &tree_frame.result;

    // The render processed this frame's queued touch events, so the pressed
    // key can differ from the pre-render sample; that difference is what
    // demands the repaint showing the press/release inversion.
    let pressed_after = PRESSABLE.iter().copied().find(|k| state.tree.is_pressed(k));
    let step_of = |down: &str, up: &str| {
        if result.clicks.contains_key(up) {
            Some(Step::Up)
        } else if result.clicks.contains_key(down) {
            Some(Step::Down)
        } else {
            None
        }
    };
    // Positions are reported against the slider the touch began on, so they
    // keep arriving once the finger strays off it, and run past both ends.
    // A release drained with the last move leaves no drag,
    // only the release click at the point the finger came up.
    let brightness_drag = result
        .drags
        .get(ui::BRIGHTNESS_SLIDER_KEY)
        .or_else(|| result.clicks.get(ui::BRIGHTNESS_SLIDER_KEY))
        .filter(|hit| hit.width > 0.0)
        .map(|hit| (hit.x / hit.width).clamp(0.0, 1.0));
    SettingsTrayRenderOutput {
        brightness_step: step_of(ui::BRIGHTNESS_DOWN_KEY, ui::BRIGHTNESS_UP_KEY),
        brightness_drag,
        volume_step: step_of(ui::VOLUME_DOWN_KEY, ui::VOLUME_UP_KEY),
        night_mode_tapped: result.clicks.contains_key(ui::NIGHT_MODE_KEY),
        close_tapped: result.clicks.contains_key(ui::CLOSE_KEY),
        pressed_changed: pressed_after != pressed_derived,
        outcome: tree_frame.outcome(),
    }
}

#[cfg(test)]
mod view_tests {
    use bmc_system_overlay::{DeclineReason, Language, Snapshot};

    use super::*;

    #[test]
    fn view_contains_runtime_state_and_setup_ap_status() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(Some("braiins-deck".to_owned()), now);
        overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
            brightness: true,
            sound: true,
            wifi_setup: true,
            alarms: true,
        });
        overlay.brightness = 70;
        overlay.ip = Some("192.168.1.42".to_owned());
        overlay.wifi_signal = Some(-52);
        overlay.ssid = Some("Braiins-WiFi".to_owned());
        overlay.on_wifi_ap(Some("Deck setup"));

        let view = overlay.view(now, &english());

        assert_eq!(view.brightness, 70);
        assert_eq!(view.hostname.as_deref(), Some("braiins-deck"));
        assert_eq!(view.ip.as_deref(), Some("192.168.1.42"));
        assert_eq!(view.wifi_signal, Some(-52));
        assert_eq!(view.ssid.as_deref(), Some("Braiins-WiFi"));
        assert_eq!(view.setup_ssid.as_deref(), Some("Deck setup"));
        assert!(view.wifi_button);
        assert_eq!(
            view.status, None,
            "an active setup AP silences the reconfigure notice"
        );
    }

    #[test]
    fn a_decline_reaches_the_status_with_its_reason() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_restart_declined(RestartDeclined::Reason(DeclineReason::UpgradeInProgress));
        let english = english();
        assert_eq!(
            overlay.view(Instant::now(), &english).status,
            Some(ui::Status {
                action: ui::Action::Restart,
                phase: ui::Phase::Failed,
                reason: Some("An upgrade is in progress".to_owned()),
            })
        );
    }

    #[test]
    fn a_shown_decline_reason_follows_a_language_switch() {
        let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/intl/profile-languages");
        let translations = bmc_intl::Translations::load(&[profile]).0;
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_restart_declined(RestartDeclined::Reason(DeclineReason::UpgradeInProgress));

        let reason = |language| {
            overlay
                .view(now, &translations.formatter(language))
                .status
                .and_then(|status| status.reason)
        };

        let english = "An upgrade is in progress";
        assert_eq!(reason(Language::EN_GB).as_deref(), Some(english));
        let chinese = reason(Language::ZH);
        assert!(
            chinese.as_deref().is_some_and(|reason| reason != english),
            "the reason under the title must not stay in the language it was declined in: {chinese:?}"
        );
    }

    #[test]
    fn restart_wins_a_tie() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.restart.tick(true, now);
        overlay.button.tick(true, now);
        let status = overlay
            .view(now, &english())
            .status
            .expect("BUG: two holds are running");
        assert_eq!(status.action, ui::Action::Restart);
        assert_eq!(status.reason, None, "a hold carries no reason");
    }

    #[test]
    fn night_mode_event_reflects_into_view() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        // Night mode shows only on a v2 compositor; establish one so the event
        // is not gated off by the v1 fallback.
        overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
            brightness: true,
            sound: true,
            wifi_setup: true,
            alarms: true,
        });
        overlay.on_night_mode(true, Some("06:30"));
        assert_eq!(
            overlay.view(now, &english()).night_mode,
            Some(NightModeView {
                active: true,
                until: Some("06:30".to_owned()),
            }),
            "the night_mode event must reflect verbatim into the view"
        );
    }

    #[test]
    fn empty_setup_ap_ssid_does_not_enter_setup_view() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_wifi_ap(Some(""));
        assert_eq!(
            overlay.view(now, &english()).setup_ssid,
            None,
            "an empty AP SSID means setup inactive — the setup view must not show"
        );
    }

    #[test]
    fn v1_compositor_shows_brightness_only() {
        let now = Instant::now();
        let overlay = SettingsTrayOverlay::new(None, now);
        // No capabilities event ever arrived (v1 compositor).
        let view = overlay.view(now, &english());
        assert!(view.show_brightness, "brightness is v1");
        assert!(!view.show_volume, "volume is v2-only");
        assert!(view.night_mode.is_none(), "night mode is v2-only");
        assert!(!view.show_restart, "restart is v2-only");
        assert!(
            !view.wifi_button,
            "v1 cannot say whether the board supports WiFi setup"
        );
    }

    #[test]
    fn capabilities_decide_the_optional_controls() {
        let now = Instant::now();
        for (sound, wifi_setup) in [(false, false), (true, true)] {
            let mut overlay = SettingsTrayOverlay::new(None, now);
            overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
                brightness: true,
                sound,
                wifi_setup,
                alarms: false,
            });
            let view = overlay.view(now, &english());
            assert_eq!(view.show_volume, sound);
            assert_eq!(view.wifi_button, wifi_setup);
            assert!(
                view.night_mode.is_some(),
                "night mode shows on every v2 compositor"
            );
            assert!(view.show_restart, "restart shows on every v2 compositor");
        }
    }

    struct StaticEnv {
        snapshot: Option<Snapshot>,
    }

    impl Env for StaticEnv {
        fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
            // Mimic the prober contract: the fixed snapshot is the first
            // version, so a caller that has folded it in gets no re-read.
            if seen.is_some() {
                return None;
            }
            self.snapshot.clone().map(|snapshot| VersionedSnapshot {
                version: SnapshotVersion::FIRST,
                snapshot,
            })
        }
    }

    #[test]
    fn tick_reflects_snapshot_into_view() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.env = Box::new(StaticEnv {
            snapshot: Some(Snapshot {
                ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
                station_ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
                station_ssid: Some("Braiins-WiFi".to_owned()),
                wifi_signal_dbm: Some(-52),
                cable_uplink: false,
            }),
        });

        let _ = overlay.tick(now);
        let view = overlay.view(now, &english());

        assert_eq!(view.ip.as_deref(), Some("192.168.1.42"));
        assert_eq!(view.ssid.as_deref(), Some("Braiins-WiFi"));
        assert_eq!(view.wifi_signal, Some(-52));
    }

    // The versioned read only pays off if the ~30 Hz animation ticks stop
    // re-reading an unchanged snapshot, and that requires the overlay to hand
    // the version it last folded in back to the source.
    #[test]
    fn tick_passes_folded_version_back_to_the_source() {
        struct VersionAssertEnv;
        impl Env for VersionAssertEnv {
            fn snapshot_if_changed(
                &self,
                seen: Option<SnapshotVersion>,
            ) -> Option<VersionedSnapshot> {
                let Some(seen) = seen else {
                    return Some(VersionedSnapshot {
                        version: SnapshotVersion::FIRST,
                        snapshot: Snapshot {
                            ipv4: None,
                            station_ipv4: None,
                            station_ssid: Some("Braiins-WiFi".to_owned()),
                            wifi_signal_dbm: None,
                            cable_uplink: false,
                        },
                    });
                };
                assert_eq!(
                    seen,
                    SnapshotVersion::FIRST,
                    "the overlay must echo the version it folded in"
                );
                None
            }
        }

        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.env = Box::new(VersionAssertEnv);

        let _ = overlay.tick(now);
        let _ = overlay.tick(now + FRAME);
    }

    #[test]
    fn unknown_snapshot_keeps_placeholders() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.env = Box::new(StaticEnv { snapshot: None });

        let _ = overlay.tick(now);
        let view = overlay.view(now, &english());

        assert_eq!(view.ip, None);
        assert_eq!(view.ssid, None);
        assert_eq!(view.wifi_signal, None);
    }

    #[test]
    fn signal_jitter_within_one_icon_band_does_not_dirty_content() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.ip = Some("192.168.1.42".to_owned());
        overlay.ssid = Some("Braiins-WiFi".to_owned());
        overlay.wifi_signal = Some(-52);
        overlay.env = Box::new(StaticEnv {
            snapshot: Some(Snapshot {
                ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
                station_ipv4: Some(Ipv4Addr::new(192, 168, 1, 42)),
                station_ssid: Some("Braiins-WiFi".to_owned()),
                wifi_signal_dbm: Some(-57),
                cable_uplink: false,
            }),
        });
        let _ = overlay.take_content_dirty();

        let _ = overlay.tick(now);

        assert_eq!(overlay.wifi_signal, Some(-57), "retain the latest reading");
        assert!(
            !overlay.content_dirty(),
            "unchanged rendered signal band must preserve the attached content"
        );
    }

    #[test]
    fn the_tray_speaks_the_language_it_was_handed() {
        use bmc_render::renderer::test_support::ShapingRecorder;

        let profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/intl/profile-languages");
        let translations = bmc_intl::Translations::load(&[profile]).0;
        let drawn_in = |language| {
            let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
            overlay.env = Box::new(NoNetworkEnv);
            let mut recorder = ShapingRecorder::new(1_280.0, 480.0);
            let _ = overlay.render(
                &mut recorder,
                OverlayViewport::rectangular(1_280, 480),
                &translations.formatter(language),
                FrameKind::Fresh,
            );
            recorder
        };
        let english = drawn_in(Language::EN_GB);
        let english = english.drawn_texts();
        let chinese = drawn_in(Language::ZH);
        let chinese = chinese.drawn_texts();

        let brightness = "Brightness";
        assert!(english.contains(&brightness), "{english:?}");
        assert!(
            !chinese.contains(&brightness) && chinese.len() == english.len(),
            "the tray must speak the language it was handed: {chinese:?}"
        );
    }

    #[test]
    fn an_ip_change_alone_dirties_content() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.ip = Some("192.168.1.42".to_owned());
        overlay.ssid = Some("Braiins-WiFi".to_owned());
        overlay.wifi_signal = Some(-52);
        overlay.env = Box::new(StaticEnv {
            snapshot: Some(Snapshot {
                ipv4: Some(Ipv4Addr::new(192, 168, 1, 43)),
                station_ipv4: Some(Ipv4Addr::new(192, 168, 1, 43)),
                station_ssid: Some("Braiins-WiFi".to_owned()),
                wifi_signal_dbm: Some(-52),
                cable_uplink: false,
            }),
        });
        let _ = overlay.take_content_dirty();

        let _ = overlay.tick(now);

        assert!(
            overlay.content_dirty(),
            "a new lease must repaint the compact header's IP address"
        );
    }

    #[test]
    fn signal_crossing_into_another_icon_band_dirties_content() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.wifi_signal = Some(-52);
        overlay.env = Box::new(StaticEnv {
            snapshot: Some(Snapshot {
                ipv4: None,
                station_ipv4: None,
                station_ssid: None,
                wifi_signal_dbm: Some(-76),
                cable_uplink: false,
            }),
        });
        let _ = overlay.take_content_dirty();

        let _ = overlay.tick(now);

        assert!(
            overlay.content_dirty(),
            "a different rendered signal band must invalidate the attached content"
        );
    }

    #[test]
    fn plugging_the_cable_in_dirties_content() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.ip = Some("10.33.50.103".to_owned());
        overlay.env = Box::new(StaticEnv {
            snapshot: Some(Snapshot {
                ipv4: Some(Ipv4Addr::new(10, 33, 50, 103)),
                station_ipv4: Some(Ipv4Addr::new(10, 33, 50, 103)),
                station_ssid: None,
                wifi_signal_dbm: None,
                cable_uplink: true,
            }),
        });
        let _ = overlay.take_content_dirty();

        let _ = overlay.tick(now);

        assert!(overlay.content_dirty(), "the row must switch to the cable");
        assert!(overlay.view(now, &english()).cable.carries_uplink);
    }

    #[test]
    fn a_cable_that_parks_the_setup_ap_outranks_it() {
        let mut view = SettingsTrayView::resting();
        view.setup_ssid = Some("Mini-Setup".to_owned());
        assert!(matches!(wifi_view(&view), WifiView::Setup { .. }));
        view.cable.carries_uplink = true;
        assert!(matches!(wifi_view(&view), WifiView::Cable));
    }

    #[test]
    fn a_cable_that_parks_the_setup_ap_takes_the_line_from_the_setup() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_platform_capabilities(PlatformCaps {
            wifi: true,
            cable_parks_setup_ap: true,
            ..PlatformCaps::default()
        });
        overlay.on_wifi_ap(Some("Mini-Setup"));
        overlay.cable.carries_uplink = true;

        let view = overlay.view(now, &english());
        assert!(
            matches!(wifi_view(&view), WifiView::Cable),
            "the platform's hotplug parks this board's AP once the cable is in"
        );
    }

    #[test]
    fn an_ethernet_port_alone_keeps_the_setup_ap_on_the_line() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_platform_capabilities(PlatformCaps {
            wifi: true,
            ethernet: true,
            ..PlatformCaps::default()
        });
        overlay.on_wifi_ap(Some("Mini-Setup"));
        overlay.cable.carries_uplink = true;

        let view = overlay.view(now, &english());
        assert!(
            matches!(
                wifi_view(&view),
                WifiView::Setup {
                    ap_ssid: "Mini-Setup"
                }
            ),
            "a port alone says nothing of what a cable does to the setup AP"
        );
    }

    #[test]
    fn learning_the_cable_parks_nothing_dirties_content() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        let _ = overlay.take_content_dirty();

        overlay.on_platform_capabilities(PlatformCaps {
            wifi: true,
            ..PlatformCaps::default()
        });

        assert!(
            overlay.content_dirty(),
            "a setup the cable hid may now take the line"
        );
    }

    #[test]
    fn a_cable_that_parks_nothing_shows_outside_a_setup() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_platform_capabilities(PlatformCaps {
            wifi: true,
            ..PlatformCaps::default()
        });
        overlay.cable.carries_uplink = true;

        let view = overlay.view(now, &english());
        assert!(
            matches!(wifi_view(&view), WifiView::Cable),
            "with no setup running, the cable carries the uplink"
        );
    }

    #[test]
    fn a_cable_that_parks_nothing_leaves_the_setup_ap_on_the_line() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_platform_capabilities(PlatformCaps {
            wifi: true,
            ..PlatformCaps::default()
        });
        overlay.on_wifi_ap(Some("Deck setup"));
        overlay.cable.carries_uplink = true;

        let view = overlay.view(now, &english());
        assert!(
            matches!(
                wifi_view(&view),
                WifiView::Setup {
                    ap_ssid: "Deck setup"
                }
            ),
            "bmc raises this board's AP, and a cable leaves it up"
        );
    }
}

/// A Deck-sized tray with every control, one frame drawn, and a finger just put down on Restart.
#[cfg(test)]
fn deck_tray_pressing_restart() -> (SettingsTrayOverlay, OverlayViewport) {
    use bmc_render::renderer::test_support::ShapingRecorder;

    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    overlay.env = Box::new(NoNetworkEnv);
    overlay.caps = Some(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
        alarms: true,
    });
    let viewport = OverlayViewport::rectangular(1_280, 480);
    // Hit regions are the previous frame's, so a touch needs one frame drawn before it.
    let mut warm_up = ShapingRecorder::new(1_280.0, 480.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let label = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == "Restart")
        .expect("BUG: the Deck tray captions its restart button");
    // The button sits right above its caption.
    let (x, y) = (label.x + label.max_width / 2.0, label.y - 16.0);
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(x),
        y: f64::from(y),
    });
    (overlay, viewport)
}

#[cfg(test)]
mod wake_tests {
    use super::*;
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

    // A press only becomes `is_pressed` during a render, and the hold FSM
    // reads it on the next tick, so the render must ask for that tick.
    #[test]
    fn a_press_read_back_asks_for_a_rebuild() {
        let (mut overlay, viewport) = deck_tray_pressing_restart();
        let outcome = overlay.render(
            &mut ShapingRecorder::new(1_280.0, 480.0),
            viewport,
            &english(),
            FrameKind::Fresh,
        );
        assert!(
            overlay.render_state.tree.is_pressed(ui::RESTART_KEY),
            "the touch must land on the restart button"
        );
        assert_eq!(outcome.next, NextFrame::Rebuild);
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
}

#[cfg(test)]
mod volume_echo_tests {
    use super::*;

    fn overlay() -> SettingsTrayOverlay {
        SettingsTrayOverlay::new(None, Instant::now())
    }

    #[test]
    fn echo_is_dropped_within_the_settle_window_and_honored_after() {
        let t0 = Instant::now();
        let mut o = overlay();
        o.volume = 40;
        o.apply_render_output(
            SettingsTrayRenderOutput {
                volume_step: Some(Step::Up),
                ..Default::default()
            },
            t0,
        );
        assert_eq!(o.volume, 50);
        o.on_volume_at(50, t0 + STEP_ECHO_SETTLE / 2);
        assert_eq!(
            o.volume, 50,
            "echo within the settle window must be dropped"
        );

        o.on_volume_at(70, t0 + STEP_ECHO_SETTLE);
        assert_eq!(o.volume, 70, "external changes resume after the window");
    }

    #[test]
    fn idle_event_moves_the_knob() {
        let mut o = overlay();
        o.on_volume(15);
        assert_eq!(o.volume, 15);
    }
}

#[cfg(test)]
mod step_tests {
    use super::*;

    fn volume_up() -> SettingsTrayRenderOutput {
        SettingsTrayRenderOutput {
            volume_step: Some(Step::Up),
            ..Default::default()
        }
    }

    #[test]
    fn steps_clamp_to_their_ranges() {
        assert_eq!(step_value(95, Step::Up, ui::MIN_BRIGHTNESS, 100), 100);
        assert_eq!(step_value(15, Step::Down, ui::MIN_BRIGHTNESS, 100), 10);
        assert_eq!(step_value(5, Step::Down, 0, 100), 0);
        assert_eq!(step_value(40, Step::Up, 0, 100), 50);
    }

    fn brightness_drag(fraction: f32) -> SettingsTrayRenderOutput {
        SettingsTrayRenderOutput {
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
        overlay.brightness = 50;
        for _ in 0..10 {
            overlay.apply_render_output(brightness_drag(0.45), t0);
        }
        assert!(
            overlay.drain_settings_requests().is_empty(),
            "ten frames inside one stop must not queue a write"
        );
        overlay.apply_render_output(brightness_drag(0.5), t0);
        overlay.apply_render_output(brightness_drag(0.5), t0);
        assert_eq!(
            overlay.drain_settings_requests(),
            vec![SettingsRequest::SetBrightness(55)],
            "reaching a stop writes once, holding there writes no more"
        );
        assert_eq!(overlay.brightness, 55);
    }

    /// A finger resting on the boundary between two stops
    /// rounds to a different one every frame. The value may flap; the requests may not.
    #[test]
    fn a_flapping_drag_sends_at_most_one_request_per_interval() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.brightness = 50;
        let frames = 30;
        for frame in 0..=frames {
            let fraction = if frame % 2 == 0 { 0.5 } else { 0.45 };
            overlay.apply_render_output(brightness_drag(fraction), t0 + FRAME * frame);
        }
        let sent = overlay.drain_settings_requests().len();
        let span = FRAME * frames;
        #[expect(
            clippy::integer_division,
            reason = "whole intervals elapsed, plus the send at the first frame"
        )]
        let most = 1 + span.as_millis() / BRIGHTNESS_SEND_INTERVAL.as_millis();
        assert!(
            (2..=most).contains(&(sent as u128)),
            "{sent} requests over {span:?}: the throttle allows {most} and must let some through"
        );
    }

    #[test]
    fn lifting_the_finger_sends_the_stop_it_left_on() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.brightness = 50;
        overlay.apply_render_output(brightness_drag(0.5), t0);
        overlay.apply_render_output(brightness_drag(0.55), t0 + FRAME);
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
        assert_eq!(overlay.brightness, 60);
    }

    /// A finger that stops moving raises no touch event and no render,
    /// so the held-back stop has to go out on a tick, and the tick has to come.
    #[test]
    fn a_still_finger_gets_its_stop_on_the_tick_it_comes_due() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.env = Box::new(NoNetworkEnv);
        overlay.brightness = 50;
        overlay.apply_render_output(brightness_drag(0.5), t0);
        overlay.apply_render_output(brightness_drag(0.55), t0 + FRAME);
        let _ = overlay.drain_settings_requests();

        let early = t0 + BRIGHTNESS_SEND_INTERVAL / 2;
        let outcome = overlay.tick(early);
        assert!(overlay.drain_settings_requests().is_empty(), "not due yet");
        assert!(
            outcome
                .next_wake
                .is_some_and(|wake| wake <= t0 + BRIGHTNESS_SEND_INTERVAL),
            "the tick must wake by the time the stop comes due: {outcome:?}"
        );

        let _ = overlay.tick(t0 + BRIGHTNESS_SEND_INTERVAL);
        assert_eq!(
            overlay.drain_settings_requests(),
            vec![SettingsRequest::SetBrightness(60)]
        );
    }

    #[test]
    fn dragging_to_the_left_end_stops_at_the_floor() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.brightness = 50;
        overlay.apply_render_output(brightness_drag(0.0), t0);
        assert_eq!(overlay.brightness, ui::MIN_BRIGHTNESS);
        assert_eq!(
            overlay.drain_settings_requests(),
            vec![SettingsRequest::SetBrightness(ui::MIN_BRIGHTNESS)]
        );
    }

    #[test]
    fn a_drag_holds_the_echo_off_the_way_a_tap_does() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.brightness = 50;
        overlay.apply_render_output(brightness_drag(1.0), t0);
        overlay.on_brightness_at(50, t0 + Duration::from_millis(100));
        assert_eq!(
            overlay.brightness, 100,
            "the echo of the value we replaced must not snap the thumb back"
        );
    }

    #[test]
    fn volume_taps_compound_locally_and_extend_the_settle_window() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.volume = 40;
        overlay.apply_render_output(volume_up(), t0);
        let t1 = t0 + Duration::from_millis(300);
        overlay.apply_render_output(volume_up(), t1);
        let t2 = t1 + Duration::from_millis(300);
        overlay.apply_render_output(volume_up(), t2);
        assert_eq!(overlay.volume, 70, "three +10 taps compound from 40");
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
            overlay.volume, 70,
            "a stale echo inside the settle window is dropped"
        );
        assert!(
            overlay.volume_echo_blocked(t0 + STEP_ECHO_SETTLE + Duration::from_millis(100)),
            "the last tap extended the window past the first tap's deadline"
        );
        assert!(!overlay.volume_echo_blocked(t2 + STEP_ECHO_SETTLE));
    }

    #[test]
    fn brightness_taps_compound_locally_and_extend_the_settle_window() {
        let t0 = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, t0);
        overlay.brightness = 40;
        let brightness_up = || SettingsTrayRenderOutput {
            brightness_step: Some(Step::Up),
            ..Default::default()
        };
        overlay.apply_render_output(brightness_up(), t0);
        let t1 = t0 + Duration::from_millis(300);
        overlay.apply_render_output(brightness_up(), t1);
        let t2 = t1 + Duration::from_millis(300);
        overlay.apply_render_output(brightness_up(), t2);
        assert_eq!(overlay.brightness, 70, "three +10 taps compound from 40");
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
            overlay.brightness, 70,
            "a stale echo inside the settle window is dropped"
        );
        assert!(
            overlay.brightness_echo_blocked(t0 + STEP_ECHO_SETTLE + Duration::from_millis(100)),
            "the last tap extended the window past the first tap's deadline"
        );
        assert!(!overlay.brightness_echo_blocked(t2 + STEP_ECHO_SETTLE));
    }

    #[test]
    fn boundary_taps_stay_clamped_but_still_send() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.volume = 100;
        overlay.brightness = ui::MIN_BRIGHTNESS;
        overlay.apply_render_output(volume_up(), now);
        overlay.apply_render_output(
            SettingsTrayRenderOutput {
                brightness_step: Some(Step::Down),
                ..Default::default()
            },
            now,
        );
        assert_eq!(overlay.volume, 100);
        assert_eq!(overlay.brightness, ui::MIN_BRIGHTNESS);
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
        overlay.apply_render_output(
            SettingsTrayRenderOutput {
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

    #[test]
    fn read_back_changes_repaint_on_the_next_tick() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.content_dirty = false;
        overlay.apply_render_output(volume_up(), now);
        assert!(
            !overlay.content_dirty,
            "read-back must not set content_dirty in the same pass (the host \
             consumes it right after the stale paint)"
        );
        let outcome = overlay.tick(now + Duration::from_millis(10));
        assert!(
            overlay.content_dirty,
            "the queued repaint becomes a dirty tick"
        );
        assert!(outcome.wants_render);

        overlay.content_dirty = false;
        overlay.apply_render_output(
            SettingsTrayRenderOutput {
                pressed_changed: true,
                ..Default::default()
            },
            now,
        );
        assert!(overlay.tick(now + Duration::from_millis(20)).wants_render);
    }
}

#[cfg(test)]
mod replay_tests {
    use bmc_render::renderer::test_support::ShapingRecorder;

    use super::*;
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
        .outcome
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
        let (mut overlay, viewport) = deck_tray_pressing_restart();
        let replays = drive_frames(&mut overlay, viewport, FRAMES);
        assert!(
            matches!(overlay.restart, RestartState::Holding { .. }),
            "the finger still holds Restart"
        );
        assert_eq!(
            replays,
            FRAMES - 2,
            "only the press and the start of the hold build a tree"
        );
    }

    #[test]
    fn a_dismiss_cancels_a_live_hold() {
        let (mut overlay, viewport) = deck_tray_pressing_restart();
        let _ = drive_frames(&mut overlay, viewport, 3);
        assert!(matches!(overlay.restart, RestartState::Holding { .. }));

        overlay.on_preempted(true);
        assert_eq!(
            overlay.restart,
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
                    &mut ShapingRecorder::new(1_280.0, 480.0),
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
}

/// The slider driven through real frames: the touch events queue on the tree,
/// and the frame that drains them reports what the finger did.
#[cfg(test)]
mod slider_release_tests {
    use bmc_render::renderer::test_support::{DrawnRect, ShapingRecorder};

    use super::*;

    fn bmm101() -> OverlayViewport {
        OverlayViewport::rectangular(480, 320)
    }

    fn frame(
        state: &mut SettingsTrayRenderState,
        view: &SettingsTrayView,
        now: Instant,
    ) -> (SettingsTrayRenderOutput, ShapingRecorder) {
        let mut recorder = ShapingRecorder::new(480.0, 320.0);
        let english = english();
        let output = render_settings_tray(
            &mut recorder,
            bmm101(),
            state,
            view,
            &english,
            OverlayFrame {
                kind: FrameKind::Fresh,
                layering: Layering::Unlayered,
                now,
            },
        );
        (output, recorder)
    }

    /// The slider's track: the widest bar no taller than a track the frame drew.
    /// The fill drawn over it is narrower, and the panel's own fills are taller.
    fn track(recorder: &ShapingRecorder) -> DrawnRect {
        const TRACK_H: f32 = 8.0;
        recorder
            .rects
            .iter()
            .copied()
            .filter(|rect| rect.h <= TRACK_H)
            .max_by(|a, b| a.w.total_cmp(&b.w))
            .expect("BUG: the BMM101 tray draws its slider track")
    }

    fn point(x: f32, y: f32) -> (f64, f64) {
        (f64::from(x), f64::from(y))
    }

    /// A warmed-up tray at `t0`, and where its slider's track lies.
    fn warmed_up(t0: Instant) -> (SettingsTrayRenderState, SettingsTrayView, DrawnRect) {
        let mut state = SettingsTrayRenderState::new(t0);
        let view = SettingsTrayView::resting();
        // Hit regions are the previous frame's, so a touch needs one frame drawn before it.
        let (_, recorder) = frame(&mut state, &view, t0);
        (state, view, track(&recorder))
    }

    #[test]
    fn a_release_drained_with_its_last_move_keeps_the_stop_it_left_on() {
        let t0 = Instant::now();
        let (mut state, view, track) = warmed_up(t0);
        let y = track.y + track.h / 2.0;
        let (down_x, down_y) = point(track.x + track.w * 0.2, y);
        let (up_x, up_y) = point(track.x + track.w * 0.8, y);
        state.tree.push_touch(TouchEvent::Down {
            id: 0,
            x: down_x,
            y: down_y,
        });
        state.tree.push_touch(TouchEvent::Motion {
            id: 0,
            x: up_x,
            y: up_y,
        });
        state.tree.push_touch(TouchEvent::Up { id: 0 });
        let (output, _) = frame(&mut state, &view, t0 + FRAME);
        let fraction = output
            .brightness_drag
            .expect("the release reports where the finger came up");
        assert!(
            (0.75..=0.85).contains(&fraction),
            "the finger came up at 0.8 of the track, the slider reads {fraction}"
        );
    }

    #[test]
    fn a_tap_drained_in_one_frame_still_sets_the_slider() {
        let t0 = Instant::now();
        let (mut state, view, track) = warmed_up(t0);
        let (x, y) = point(track.x + track.w * 0.3, track.y + track.h / 2.0);
        state.tree.push_touch(TouchEvent::Down { id: 0, x, y });
        state.tree.push_touch(TouchEvent::Up { id: 0 });
        let (output, _) = frame(&mut state, &view, t0 + FRAME);
        let fraction = output
            .brightness_drag
            .expect("a tap on the track sets the slider");
        assert!(
            (0.25..=0.35).contains(&fraction),
            "the tap landed at 0.3 of the track, the slider reads {fraction}"
        );
    }
}

#[cfg(test)]
mod slide_tests {
    use super::*;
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
}

#[cfg(all(test, target_os = "linux"))]
mod static_layer_gl;
