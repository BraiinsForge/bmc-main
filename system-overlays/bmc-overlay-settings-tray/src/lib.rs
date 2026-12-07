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

//! Swipe-from-top settings tray. On the Deck: a main page of sliders and quick tiles,
//! and a Settings app with the alarms, the network and the system, built from the Forge UI library.
//! On the BMM101: the station info over a brightness slider and labelled buttons for night mode,
//! a hold-to-confirm restart and Wi-Fi reconfigure; on the round BFM100, the same as round icon
//! controls.
//!
//! The surface is fullscreen with a full input region so the tray blocks scene
//! swipes behind it while up. It dismisses via its close button, an inactivity timeout,
//! or an upward swipe on any screen but the Deck's Settings.

pub mod alarm_editor;
mod alarm_list;
mod alarms;
mod dismiss;
mod fsm;
mod icons;
pub mod ui;

use std::net::Ipv4Addr;
use std::time::{Duration, Instant, SystemTime};

use bmc_forge_ui::Theme;
use bmc_forge_ui::motion::{Hold, HoldLength, Ripple, RippleSample, Shake};
use bmc_intl::{Intl, format_lazy};
use bmc_render::renderer::Renderer;
use bmc_system_overlay::AlarmResult;
use bmc_system_overlay::{
    Anchor, FrameKind, InputRegion, Layer, LayerConfig, Layering, NextFrame, OverlayFrame,
    OverlayViewport, PlatformCaps, RenderOutcome, RestartDeclined, SURFACE_LAYERING, ScreenEdge,
    SettingsAlarm, SettingsRequest, SnapshotVersion, SystemOverlay, TickOutcome, TouchEvent,
    TouchInput, TreeUi, VersionedSnapshot,
};

use crate::dismiss::Pt;
use crate::fsm::{ButtonState, FsmAction, RestartAction, RestartState};
use crate::ui::settings::alarms::editor::EditorView;
use crate::ui::settings::alarms::{AlarmData, AlarmListView};
use crate::ui::settings::clock::HourFormat;
use crate::ui::settings::system::{RestartHint, SystemView};
use crate::ui::settings::{
    Category, Connection, HoldFeedback, NetworkPage, ReconfigureHint, Screen, SettingsScreen,
};
use crate::ui::{Panel, WifiView};

/// Idle wake cadence for re-reading the connectivity snapshot while up.
const NETWORK_REFRESH: Duration = Duration::from_secs(2);

/// Idle period after which the main page auto-dismisses.
const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(15);

/// Idle period after which any other screen auto-dismisses:
/// long enough to read a page or set an alarm in peace.
const SETTINGS_INACTIVITY_TIMEOUT: Duration = Duration::from_mins(10);

/// Least time between two volume requests from a drag, as for brightness.
const VOLUME_SEND_INTERVAL: Duration = Duration::from_millis(150);

/// How long the night tile shows the state it was turned to before bmc confirms it;
/// no answer by then, and it shows what bmc last said.
const NIGHT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// A request that answers within this long never shows that it is waiting.
const PENDING_SHOWS_AFTER: Duration = Duration::from_millis(300);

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

/// The connectivity source and the wall clock, injected for testing.
trait Env {
    /// Latest snapshot and its version when the content changed since `seen`
    /// (`None` = nothing seen yet); `None` — with no allocation — otherwise.
    fn snapshot_if_changed(&self, seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot>;

    /// The wall clock the alarm countdowns read.
    fn wall_clock(&self) -> SystemTime {
        SystemTime::now()
    }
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
    pub screen: Screen,
    /// Whether the compositor lists alarms, which gives Settings its Alarms category.
    pub offers_alarms: bool,
    pub alarm_data: AlarmData,
    pub alarm_list: AlarmListView,
    /// The alarm editor, while it is open.
    pub editor: Option<EditorView>,
    pub system: SystemView,
    pub system_version: Option<String>,
    /// The control under the finger and its ripple.
    pub press: Option<(String, RippleSample)>,
    /// The slider under the finger.
    pub dragging: Option<ui::main_page::MainSlider>,
    /// The night tile has waited for bmc long enough to say so.
    pub night_pending: bool,
    pub reconfigure: ReconfigureHint,
    pub reconfigure_feedback: HoldFeedback,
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
            screen: Screen::Main,
            offers_alarms: true,
            alarm_data: AlarmData::default(),
            alarm_list: AlarmListView::default(),
            editor: None,
            system: SystemView::default(),
            system_version: None,
            press: None,
            dragging: None,
            night_pending: false,
            reconfigure: ReconfigureHint::Rest,
            reconfigure_feedback: HoldFeedback::default(),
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
            self.offers_alarms = caps.alarms;
        } else {
            self.show_volume = false;
            self.night_mode = None;
            self.show_restart = false;
            self.wifi_button = false;
            self.offers_alarms = false;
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
pub(crate) enum Step {
    Down,
    Up,
}

/// What the touches resolved before a frame mean to the tray.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct TrayInput {
    pub brightness_step: Option<Step>,
    /// Where along the brightness slider the finger is, while it is down.
    pub brightness_drag: Option<f32>,
    pub volume_step: Option<Step>,
    /// Where along the volume slider the finger is, while it is down.
    pub volume_drag: Option<f32>,
    pub night_mode_tapped: bool,
    pub close_tapped: bool,
    pub nav: Option<Nav>,
}

/// A tap that moves the tray to another screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nav {
    OpenSettings,
    Back,
    Category(Category),
}

impl Nav {
    fn from_touches(touches: &TouchInput) -> Option<Self> {
        let (key, _) = touches.click.as_ref()?;
        match key.as_str() {
            ui::settings::OPEN_KEY | ui::main_page::ALARMS_KEY => Some(Self::OpenSettings),
            ui::settings::BACK_KEY => Some(Self::Back),
            key => Category::from_key(key).map(Self::Category),
        }
    }
}

impl TrayInput {
    #[must_use]
    pub(crate) fn from_touches(touches: &TouchInput) -> Self {
        let step_of = |down: &str, up: &str| {
            if touches.click(up).is_some() {
                Some(Step::Up)
            } else if touches.click(down).is_some() {
                Some(Step::Down)
            } else {
                None
            }
        };
        // Positions are reported against the slider the touch began on, so they
        // keep arriving once the finger strays off it, and run past both ends.
        // A release resolved with the last move leaves no held finger,
        // only the click at the point the finger came up.
        let drag = |key| {
            touches
                .held(key)
                .or_else(|| touches.click(key))
                .filter(|hit| hit.width > 0.0)
                .map(|hit| (hit.x / hit.width).clamp(0.0, 1.0))
        };
        Self {
            brightness_step: step_of(ui::BRIGHTNESS_DOWN_KEY, ui::BRIGHTNESS_UP_KEY),
            brightness_drag: drag(ui::BRIGHTNESS_SLIDER_KEY),
            volume_step: step_of(ui::VOLUME_DOWN_KEY, ui::VOLUME_UP_KEY),
            volume_drag: drag(ui::main_page::VOLUME_SLIDER_KEY),
            night_mode_tapped: touches.click(ui::NIGHT_MODE_KEY).is_some(),
            close_tapped: touches.click(ui::CLOSE_KEY).is_some(),
            nav: Nav::from_touches(touches),
        }
    }
}

/// The controls that answer a press with a ripple.
fn ripples(key: &str) -> bool {
    matches!(
        key,
        ui::settings::BACK_KEY
            | ui::settings::OPEN_KEY
            | ui::CLOSE_KEY
            | ui::WIFI_RECONFIG_KEY
            | ui::NIGHT_MODE_KEY
            | ui::main_page::ALARMS_KEY
            | ui::RESTART_KEY
    ) || Category::from_key(key).is_some()
        || alarms::Alarms::ripples(key)
}

/// The fixed point the library's motion values count their time from.
#[derive(Debug, Clone, Copy)]
struct MotionClock {
    epoch: Instant,
}

impl MotionClock {
    fn new(epoch: Instant) -> Self {
        Self { epoch }
    }

    /// `now` as the motion values take it.
    fn at(self, now: Instant) -> Duration {
        now.saturating_duration_since(self.epoch)
    }
}

/// The press under the finger, or fading after it.
#[derive(Debug, Clone, PartialEq)]
struct Press {
    key: String,
    ripple: Ripple,
}

impl Press {
    /// Follow the touches resolved for the next frame, returning the key of a press that started:
    /// a press on another control starts its own ripple,
    /// and the finger leaving lifts or slides off the one under way.
    fn track(press: &mut Option<Self>, touches: &TouchInput, now: Duration) -> Option<String> {
        let held = touches.held.as_ref();
        if let Some(current) = press.as_mut()
            && held.is_none_or(|(key, _)| *key != current.key)
        {
            if touches.click(&current.key).is_some() {
                current.ripple.lift(now);
            } else {
                current.ripple.slide_off(now);
            }
        }
        let is_current = |key: &str| press.as_ref().is_some_and(|current| current.key == key);
        if let Some((key, hit)) = held.filter(|(key, _)| ripples(key) && !is_current(key)) {
            *press = Some(Self {
                key: key.clone(),
                ripple: Ripple::from_hit(*hit, now),
            });
            Some(key.clone())
        } else if let Some((key, hit)) = touches
            .click
            .as_ref()
            .filter(|(key, _)| held.is_none() && ripples(key) && !is_current(key))
        {
            // A tap whose press and lift resolved together.
            let mut ripple = Ripple::from_hit(*hit, now);
            ripple.lift(now);
            *press = Some(Self {
                key: key.clone(),
                ripple,
            });
            Some(key.clone())
        } else {
            None
        }
    }
}

/// A hold-to-act row's feedback: the ring drawn alongside its state machine, which decides,
/// and the row's shake after a hold let go early or a press it refused.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct HoldMotion {
    hold: Option<Hold>,
    shake: Option<Shake>,
}

impl HoldMotion {
    fn start(&mut self, length: HoldLength, now: Duration) {
        self.hold = Some(Hold::new(length, now));
        self.shake = None;
    }

    /// The state machine went back to rest: a ring let go early drains and shakes the row.
    fn release(&mut self, now: Duration) {
        if self.hold.as_mut().is_some_and(|hold| hold.release(now)) {
            self.refuse(now);
        }
    }

    /// The row says no.
    fn refuse(&mut self, now: Duration) {
        self.shake = Some(Shake::new(now));
    }

    /// Lets go of the ring and the shake once each stands still at `now`.
    fn settle(&mut self, now: Duration) {
        if let Some(hold) = self.hold.as_mut() {
            // The state machine acts; polling only lets a full ring stand, then go.
            let _ = hold.poll(now);
        }
        self.hold = self.hold.filter(|hold| hold.moving(now));
        self.shake = self.shake.filter(|shake| shake.moving(now));
    }

    fn moving(&self, now: Duration) -> bool {
        self.hold.is_some_and(|hold| hold.moving(now))
            || self.shake.is_some_and(|shake| shake.moving(now))
    }

    fn feedback(&self, now: Duration) -> HoldFeedback {
        let shake = self.shake.map(|shake| shake.sample(now));
        HoldFeedback {
            ring: self.hold.and_then(|hold| hold.ring(now)),
            shake: shake.map_or(0.0, |shake| shake.offset),
            lit: shake.map_or(0.0, |shake| shake.emphasis),
        }
    }
}

const WIFI_HOLD_LENGTH: HoldLength =
    HoldLength::from_total(fsm::WIFI_HOLD).expect("BUG: the Wi-Fi hold outlasts the ring's delay");
const RESTART_HOLD_LENGTH: HoldLength = HoldLength::from_total(fsm::RESTART_HOLD)
    .expect("BUG: the restart hold outlasts the ring's delay");

/// The whole seconds a `hold` begun at `since` has left at `now`, as a hint counts them down.
fn seconds_left(hold: Duration, since: Instant, now: Instant) -> u64 {
    hold.saturating_sub(now.saturating_duration_since(since))
        .as_millis()
        .div_ceil(1_000)
        .try_into()
        .unwrap_or(u64::MAX)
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
    /// A volume taken locally that bmc has not been asked for yet.
    volume_unsent: Option<u8>,
    /// When the next volume request may go out; see [`VOLUME_SEND_INTERVAL`].
    volume_next_send: Instant,
    /// The night state a tap asked for and when, until bmc reports it.
    night_request: Option<(bool, Instant)>,
    /// The slider under the finger.
    dragging: Option<ui::main_page::MainSlider>,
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
    slide: Slide,

    /// Capability set from the compositor. `None` until the first (v2-only)
    /// capabilities event — and forever against a v1 compositor, which is the
    /// centralized v1-fallback signal: hide every v2 control.
    caps: Option<bmc_system_overlay::SettingsCaps>,

    pending_requests: Vec<SettingsRequest>,

    screen: Screen,
    system_version: Option<String>,
    alarm_data: AlarmData,
    alarms: alarms::Alarms,
    /// When the alarm screens next change with time alone, so a tick then repaints them.
    alarm_edge: Option<Instant>,
    press: Option<Press>,
    motion_clock: MotionClock,
    /// The Reconfigure Wi-Fi row's ring and shake.
    reconfigure_motion: HoldMotion,
    /// The Reconfigure Wi-Fi hint the last frame drew, so a tick sees when it is out of date.
    drawn_reconfigure: ReconfigureHint,
    /// Whether the last frame drew the night tile waiting.
    drawn_night_pending: bool,
    /// The Restart row's ring and shake.
    restart_motion: HoldMotion,
    /// The Restart hint the last frame drew, so a tick sees when it is out of date.
    drawn_restart: RestartHint,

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
            volume_unsent: None,
            volume_next_send: now,
            night_request: None,
            dragging: None,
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
            slide: Slide::default(),
            caps: None,
            pending_requests: Vec::new(),
            screen: Screen::Main,
            system_version: None,
            alarm_data: AlarmData::default(),
            alarms: alarms::Alarms::new(now),
            alarm_edge: None,
            press: None,
            motion_clock: MotionClock::new(now),
            reconfigure_motion: HoldMotion::default(),
            drawn_reconfigure: ReconfigureHint::Rest,
            drawn_night_pending: false,
            restart_motion: HoldMotion::default(),
            drawn_restart: RestartHint::Rest,
            env: Box::new(OsEnv),
        }
    }

    #[must_use]
    fn view(&self, now: Instant, intl: &Intl) -> SettingsTrayView {
        let mut view = SettingsTrayView::resting();
        view.brightness = self.brightness;
        view.volume = self.volume;
        view.night_mode = Some(NightModeView {
            active: self
                .night_request
                .map_or(self.night_active, |(target, _)| target),
            until: self.night_until.clone(),
        });
        view.status = self.status(now, intl);
        view.hostname.clone_from(&self.hostname);
        view.ip.clone_from(&self.ip);
        view.wifi_signal = self.wifi_signal;
        view.ssid.clone_from(&self.ssid);
        view.setup_ssid.clone_from(&self.setup_ssid);
        view.cable = self.cable;
        view.screen = self.screen;
        view.dragging = self.dragging;
        view.night_pending = self
            .night_request
            .is_some_and(|(_, since)| now >= since + PENDING_SHOWS_AFTER);
        view.system_version.clone_from(&self.system_version);
        view.alarm_list = self.alarms.list_view(now);
        view.editor = self.alarms.editor_view(now);
        view.alarm_data = AlarmData {
            now: self.env.wall_clock(),
            ..self.alarm_data.clone()
        };
        let motion_now = self.motion_clock.at(now);
        view.press = self.press.as_ref().and_then(|press| {
            press
                .ripple
                .sample(motion_now)
                .map(|sample| (press.key.clone(), sample))
        });
        view.reconfigure = self.reconfigure_hint(now);
        view.reconfigure_feedback = self.reconfigure_motion.feedback(motion_now);
        let restart = self.restart_hint(now);
        view.system = SystemView {
            hint: restart,
            declined_reason: (restart == RestartHint::Declined)
                .then(|| self.declined_sentence(intl))
                .flatten(),
            feedback: self.restart_motion.feedback(motion_now),
            ..SystemView::default()
        };
        view.with_caps(self.caps)
    }

    /// What the Restart row's hint says at `now`.
    fn restart_hint(&self, now: Instant) -> RestartHint {
        match self.restart {
            RestartState::Holding { since } => RestartHint::Holding {
                seconds_left: seconds_left(fsm::RESTART_HOLD, since, now),
            },
            RestartState::Pending { since } if now >= since + PENDING_SHOWS_AFTER => {
                RestartHint::Restarting
            }
            RestartState::Pending { .. }
            | RestartState::Idle {
                message_since: None,
            } => RestartHint::Rest,
            RestartState::Idle {
                message_since: Some(_),
            }
            | RestartState::Cooldown { .. } => match self.declined_reason {
                Some(RestartDeclined::Reason(_) | RestartDeclined::Worded(_)) => {
                    RestartHint::Declined
                }
                Some(RestartDeclined::Unknown) | None => RestartHint::Failed,
            },
        }
    }

    /// What the Reconfigure Wi-Fi row's hint says at `now`.
    fn reconfigure_hint(&self, now: Instant) -> ReconfigureHint {
        if self.setup_running() {
            return ReconfigureHint::SetupRunning;
        }
        match self.button {
            ButtonState::Active => ReconfigureHint::SetupRunning,
            ButtonState::Holding { since } => ReconfigureHint::Holding {
                seconds_left: seconds_left(fsm::WIFI_HOLD, since, now),
            },
            ButtonState::Pending { since } if now >= since + PENDING_SHOWS_AFTER => {
                ReconfigureHint::Starting
            }
            ButtonState::Idle {
                error_since: Some(_),
            } => ReconfigureHint::Failed,
            ButtonState::Pending { .. } | ButtonState::Idle { error_since: None } => {
                ReconfigureHint::Rest
            }
        }
    }

    /// Drops the press and hold feedback that has settled by `now`,
    /// and follows the touches resolved for its frame.
    fn advance_motion(&mut self, touches: &TouchInput, now: Instant) {
        let now = self.motion_clock.at(now);
        self.reconfigure_motion.settle(now);
        self.restart_motion.settle(now);
        self.dragging = ui::main_page::MainSlider::ALL
            .into_iter()
            .find(|slider| touches.held(slider.key()).is_some());
        let started = Press::track(&mut self.press, touches, now);
        // A row that cannot act says no to a press.
        if started.as_deref() == Some(ui::WIFI_RECONFIG_KEY) && !self.reconfigure_answers() {
            self.reconfigure_motion.refuse(now);
        }
        if started.as_deref() == Some(ui::RESTART_KEY) && !self.restart_answers() {
            self.restart_motion.refuse(now);
        }
        if self
            .press
            .as_ref()
            .is_some_and(|press| press.ripple.sample(now).is_none())
        {
            self.press = None;
        }
    }

    /// Lets go of every ripple, ring and shake: only the Deck's layout draws them,
    /// and elsewhere they would rebuild every frame for nothing.
    fn drop_motion(&mut self) {
        self.press = None;
        self.reconfigure_motion = HoldMotion::default();
        self.restart_motion = HoldMotion::default();
        self.dragging = None;
    }

    /// Whether the press or hold feedback still moves, so each frame must be built anew.
    fn motion_moving(&self, now: Instant) -> bool {
        let now = self.motion_clock.at(now);
        self.press
            .as_ref()
            .is_some_and(|press| press.ripple.moving(now))
            || self.reconfigure_motion.moving(now)
            || self.restart_motion.moving(now)
    }

    /// Start or end the Reconfigure Wi-Fi ring as its state machine went from `before` at `now`.
    fn follow_reconfigure(&mut self, before: ButtonState, now: Instant) {
        let now = self.motion_clock.at(now);
        match (before, self.button) {
            (ButtonState::Holding { .. }, ButtonState::Idle { error_since: None }) => {
                self.reconfigure_motion.release(now);
            }
            (
                ButtonState::Idle { .. } | ButtonState::Pending { .. } | ButtonState::Active,
                ButtonState::Holding { .. },
            ) => {
                self.reconfigure_motion.start(WIFI_HOLD_LENGTH, now);
            }
            _ => {}
        }
    }

    /// Start or end the Restart ring as its state machine went from `before` at `now`.
    fn follow_restart(&mut self, before: RestartState, now: Instant) {
        let now = self.motion_clock.at(now);
        match (before, self.restart) {
            (
                RestartState::Holding { .. },
                RestartState::Idle {
                    message_since: None,
                },
            ) => {
                self.restart_motion.release(now);
            }
            (
                RestartState::Idle { .. }
                | RestartState::Pending { .. }
                | RestartState::Cooldown { .. },
                RestartState::Holding { .. },
            ) => {
                self.restart_motion.start(RESTART_HOLD_LENGTH, now);
            }
            _ => {}
        }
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
        let reconfig_pressed =
            self.reconfigure_answers() && self.render_state.tree.is_pressed(ui::WIFI_RECONFIG_KEY);
        let prev = self.button;
        if self.button.tick(reconfig_pressed, now) == FsmAction::SendReconfigure {
            self.pending_requests.push(SettingsRequest::ReconfigureWifi);
        }
        if self.button != prev {
            self.content_dirty = true;
            self.follow_reconfigure(prev, now);
        }

        let tree = &self.render_state.tree;
        let restart_pressed = self.restart_offered() && tree.is_pressed(ui::RESTART_KEY);
        let prev_restart = self.restart;
        if self.restart.tick(restart_pressed, now) == RestartAction::SendRestart {
            self.pending_requests.push(SettingsRequest::Restart);
        }
        if self.restart != prev_restart {
            self.content_dirty = true;
            // The BMM layouts' button draws its hold from the state machine alone.
            if self.screen == Screen::Settings(Category::System) {
                self.follow_restart(prev_restart, now);
            }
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
            self.send_volume(now);
        }
        if !self.slide.accepts_input() {
            return;
        }
        if matches!(event, TouchEvent::Up { .. })
            && self.screen == Screen::Main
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

    /// Take `value` as the volume now and hold the echo off until the write comes back;
    /// the request itself waits for [`Self::send_volume`].
    fn take_volume(&mut self, value: u8, now: Instant) {
        self.volume = value;
        self.volume_settle_until = Some(now + STEP_ECHO_SETTLE);
        self.volume_unsent = Some(value);
    }

    /// Ask bmc for the volume taken since the last request, if any.
    fn send_volume(&mut self, now: Instant) {
        let Some(value) = self.volume_unsent.take() else {
            return;
        };
        self.pending_requests
            .push(SettingsRequest::SetVolume(value));
        self.volume_next_send = now + VOLUME_SEND_INTERVAL;
        self.volume_settle_until = Some(now + STEP_ECHO_SETTLE);
    }

    /// [`Self::send_volume`] once the throttle allows.
    fn send_volume_when_due(&mut self, now: Instant) {
        if now >= self.volume_next_send {
            self.send_volume(now);
        }
    }

    /// Apply the touches resolved for the next frame to overlay state, before it is built,
    /// and queue the resulting requests.
    fn apply_input(&mut self, input: TrayInput, now: Instant) {
        if let Some(step) = input.brightness_step {
            let b = step_value(self.brightness, step, ui::MIN_BRIGHTNESS, 100);
            self.take_brightness(b, now);
            self.send_brightness(now);
        }
        // A held finger reports a position every frame; only a new stop is
        // taken, and the request for it is throttled.
        if let Some(fraction) = input.brightness_drag {
            let b = ui::brightness_from_fraction(fraction);
            if b != self.brightness {
                self.take_brightness(b, now);
                self.send_brightness_when_due(now);
            }
        }
        if let Some(step) = input.volume_step {
            let v = step_value(self.volume, step, 0, 100);
            self.take_volume(v, now);
            self.send_volume(now);
        }
        if let Some(fraction) = input.volume_drag {
            let v = ui::volume_from_fraction(fraction);
            if v != self.volume {
                self.take_volume(v, now);
                self.send_volume_when_due(now);
            }
        }
        if input.night_mode_tapped {
            self.pending_requests.push(SettingsRequest::ToggleNightMode);
            let shown = self
                .night_request
                .map_or(self.night_active, |(target, _)| target);
            self.night_request = Some((!shown, now));
        }
        if input.close_tapped {
            self.begin_dismiss();
        }
        if let Some(nav) = input.nav {
            self.screen = match nav {
                Nav::OpenSettings => Screen::Settings(self.first_category()),
                Nav::Back => Screen::Main,
                Nav::Category(category) => Screen::Settings(category),
            };
        }
    }

    /// Mark the content dirty where the screen on show moved on with time alone:
    /// a hold's countdown, a wait that shows only once it is long, an alarm's "in …".
    fn repaint_what_time_moved(&mut self, now: Instant) {
        if self.screen == Screen::Settings(Category::Network)
            && self.reconfigure_hint(now) != self.drawn_reconfigure
        {
            self.content_dirty = true;
        }
        if self.screen == Screen::Settings(Category::System)
            && self.restart_hint(now) != self.drawn_restart
        {
            self.content_dirty = true;
        }
        if self.caps.is_some_and(|caps| caps.alarms) {
            self.alarms.tick(now);
        }
        if self.alarm_edge.is_some_and(|edge| now >= edge) {
            self.content_dirty = true;
        }
        self.alarm_edge = self
            .caps
            .is_some_and(|caps| caps.alarms)
            .then(|| {
                self.alarms.next_change(
                    now,
                    self.env.wall_clock(),
                    self.screen == Screen::Settings(Category::Alarms),
                )
            })
            .flatten();
    }

    /// Whether this Deck can start Wi-Fi setup from the tray.
    fn reconfigure_offered(&self) -> bool {
        self.caps.is_some_and(|caps| caps.wifi_setup)
    }

    /// Whether the compositor takes a restart request: every v2 one does.
    fn restart_offered(&self) -> bool {
        self.caps.is_some()
    }

    /// Whether a hold on Reconfigure Wi-Fi would act: setup is offered, and neither starting nor running already.
    fn reconfigure_answers(&self) -> bool {
        self.reconfigure_offered()
            && !self.setup_running()
            && !matches!(self.button, ButtonState::Pending { .. })
    }

    /// Whether a hold on Restart would act: the compositor takes it, and no restart is on its way.
    fn restart_answers(&self) -> bool {
        self.restart_offered()
            && !matches!(
                self.restart,
                RestartState::Pending { .. } | RestartState::Cooldown { .. }
            )
    }

    /// Whether Wi-Fi setup is up. The setup network says so, as the button's state forgets it on a reveal.
    fn setup_running(&self) -> bool {
        self.setup_ssid.is_some()
    }

    /// The category Settings opens on.
    fn first_category(&self) -> Category {
        Category::first(self.caps.is_some_and(|caps| caps.alarms))
    }

    /// How long the screen on show waits for a touch before the tray dismisses.
    fn inactivity_timeout(&self) -> Duration {
        match self.screen {
            Screen::Main => INACTIVITY_TIMEOUT,
            Screen::Settings(_) => SETTINGS_INACTIVITY_TIMEOUT,
        }
    }

    /// Arm the dismiss ramp and freeze interaction state before its first frame.
    fn begin_dismiss(&mut self) {
        if self.slide.is_dismissing() {
            return;
        }
        self.dismissing = true;
        self.slide.start_dismiss();
        // A timeout, Close or a ringing alarm drops an open draft, unsaved.
        self.alarms.close_editor();
        self.render_state.tree.cancel_touch();
        self.touch_track = None;
        // The FSMs stop advancing for the slide-out, so a hold can no longer complete.
        if matches!(self.button, ButtonState::Holding { .. }) {
            self.button = ButtonState::default();
            self.content_dirty = true;
        }
        if matches!(self.restart, RestartState::Holding { .. }) {
            self.restart = RestartState::default();
            self.content_dirty = true;
        }
        // Their rings would otherwise fill on through the slide-out, on a hold that can no longer act.
        self.reconfigure_motion = HoldMotion::default();
        self.restart_motion = HoldMotion::default();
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
        if self.screen != Screen::Main {
            self.content_dirty = true;
        }
        self.screen = Screen::Main;
        self.alarms.start_over();
        self.press = None;
        self.reconfigure_motion = HoldMotion::default();
        self.restart_motion = HoldMotion::default();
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
        if self
            .night_request
            .is_some_and(|(target, _)| target == active)
        {
            self.night_request = None;
            self.content_dirty = true;
        }
        if active != self.night_active || until != self.night_until.as_deref() {
            self.night_active = active;
            self.night_until = until.map(str::to_owned);
            self.content_dirty = true;
        }
    }

    fn on_restart_declined(&mut self, reason: RestartDeclined) {
        let now = Instant::now();
        self.declined_reason = Some(reason);
        self.restart.on_declined(now);
        // bmc's refusal is the row's "no", as a press it refuses itself.
        self.restart_motion.refuse(self.motion_clock.at(now));
        self.content_dirty = true;
    }

    fn on_time_system(&mut self, hour24: bool) {
        let clock = if hour24 {
            HourFormat::H24
        } else {
            HourFormat::H12
        };
        if self.alarm_data.clock != clock {
            self.alarm_data.clock = clock;
            self.content_dirty = true;
        }
    }

    fn on_utc_offset(&mut self, seconds: i32) {
        if self.alarm_data.utc_offset != Some(seconds) {
            self.alarm_data.utc_offset = Some(seconds);
            self.content_dirty = true;
        }
    }

    fn on_alarms(&mut self, alarms: &[SettingsAlarm]) {
        let now = Instant::now();
        let shown = self.alarms.list_view(now);
        // Even an unchanged list ends the wait for one and lets go of a switch on an alarm gone.
        self.alarms.on_list(alarms);
        if self.alarm_data.alarms.as_deref() != Some(alarms) || self.alarms.list_view(now) != shown
        {
            self.alarm_data.alarms = Some(alarms.to_vec());
            self.content_dirty = true;
        }
    }

    fn on_alarm_result(&mut self, result: AlarmResult) {
        let alarms = self.alarm_data.alarms.as_deref().unwrap_or_default();
        self.alarms.on_result(&result, alarms, Instant::now());
        self.content_dirty = true;
    }

    fn on_system_version(&mut self, version: &str) {
        if self.system_version.as_deref() != Some(version) {
            self.system_version = Some(version.to_owned());
            self.content_dirty = true;
        }
    }

    fn on_first_day_of_week(&mut self, day: bmc_system_overlay::Weekday) {
        let Some(day) = crate::ui::settings::clock::Weekday::from_wire(day) else {
            tracing::warn!(
                ?day,
                "ignoring a first day of the week the tray does not know"
            );
            return;
        };
        if self.alarm_data.first_day != day {
            self.alarm_data.first_day = day;
            self.content_dirty = true;
        }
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
        self.send_volume_when_due(now);
        if self
            .night_request
            .is_some_and(|(_, since)| now >= since + NIGHT_REQUEST_TIMEOUT)
        {
            self.night_request = None;
            self.content_dirty = true;
        }
        if self.night_request.is_some_and(|(_, since)| {
            now >= since + PENDING_SHOWS_AFTER && !self.drawn_night_pending
        }) {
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
        } else if now.duration_since(self.last_interaction) >= self.inactivity_timeout() {
            self.begin_dismiss();
        }
        self.repaint_what_time_moved(now);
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
        let pending_shows = match self.button {
            ButtonState::Pending { since } if now < since + PENDING_SHOWS_AFTER => {
                Some(since + PENDING_SHOWS_AFTER)
            }
            ButtonState::Pending { .. }
            | ButtonState::Idle { .. }
            | ButtonState::Holding { .. }
            | ButtonState::Active => None,
        };
        let restart_pending_shows = match self.restart {
            RestartState::Pending { since } if now < since + PENDING_SHOWS_AFTER => {
                Some(since + PENDING_SHOWS_AFTER)
            }
            RestartState::Pending { .. }
            | RestartState::Idle { .. }
            | RestartState::Holding { .. }
            | RestartState::Cooldown { .. } => None,
        };
        let night_edge = self.night_request.map(|(_, since)| {
            if now < since + PENDING_SHOWS_AFTER {
                since + PENDING_SHOWS_AFTER
            } else {
                since + NIGHT_REQUEST_TIMEOUT
            }
        });
        let next_wake = visible.then(|| {
            [
                slide_frame,
                fsm_edge,
                pending_shows,
                restart_pending_shows,
                night_edge,
                self.alarm_edge,
            ]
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
        let next_wake = next_wake.map(|wake| match self.volume_unsent {
            Some(_) => wake.min(self.volume_next_send),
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
        // icons' compile and upload, rasterizing the panel's text into the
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
        let touches = self.render_state.tree.resolve_input();
        self.apply_input(TrayInput::from_touches(&touches), now);
        // A press starts its hold in the frame that shows the press. Only a frame
        // touches arrived for is sure to build; a replay would not draw what changed.
        if touches.arrived && self.slide.accepts_input() {
            self.advance_buttons(now);
        }
        if self.screen == Screen::Settings(Category::Alarms) && self.slide.accepts_input() {
            let alarms = self.alarm_data.alarms.as_deref().unwrap_or_default();
            let request = self.alarms.on_touches(&touches, alarms, now);
            self.pending_requests.extend(request);
        }
        if ui::offers_settings(viewport.shape, viewport.width) {
            self.advance_motion(&touches, now);
        } else {
            self.drop_motion();
        }
        let view = self.view(now, intl);
        self.drawn_reconfigure = self.reconfigure_hint(now);
        self.drawn_night_pending = view.night_pending;
        self.drawn_restart = self.restart_hint(now);
        let outcome = render_settings_tray(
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
        // The tray draws every step of a ripple, ring, shake and wheel itself,
        // so each needs a new tree.
        if self.motion_moving(now) || self.alarms.moving(now) {
            RenderOutcome {
                next: NextFrame::Rebuild,
                ..outcome
            }
        } else {
            outcome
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
    if ui::offers_settings(viewport.shape, viewport.width) {
        let theme = Theme::default();
        return match view.screen {
            Screen::Main => main_tree(view, viewport, icons, intl, &theme),
            Screen::Settings(category) => {
                settings_tree(view, viewport, icons, intl, &theme, category)
            }
        };
    }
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

/// The Deck's main page.
fn main_tree(
    view: &SettingsTrayView,
    viewport: OverlayViewport,
    icons: icons::TrayIcons,
    intl: &Intl,
    theme: &Theme,
) -> bmc_render::tree::Node {
    #[expect(
        clippy::cast_precision_loss,
        reason = "surface sizes are far below f32 mantissa precision"
    )]
    let (width, height) = (viewport.width as f32, viewport.height as f32);
    let alarms_line = ui::settings::alarms::summary_of(intl, &view.alarm_data, &view.alarm_list);
    ui::main_page::MainPage {
        intl,
        theme,
        width,
        height,
        icons: icons.main,
        volume: view.show_volume.then_some(view.volume),
        brightness: view
            .show_brightness
            .then(|| (view.brightness, ui::brightness_fraction(view.brightness))),
        dragging: view.dragging,
        night: view
            .night_mode
            .as_ref()
            .map(|night| ui::main_page::NightTile {
                state: night.active.into(),
                pending: view.night_pending,
                next_switch: night.until.as_deref(),
            }),
        alarms: view.offers_alarms.then_some(alarms_line.as_deref()),
        connection: connection(view),
        ip: view.ip.as_deref(),
        hostname: view.hostname.as_deref(),
        press: view
            .press
            .as_ref()
            .map(|(key, sample)| (key.as_str(), *sample)),
    }
    .view()
}

/// What the Deck is online through, as the main page and Settings name it.
fn connection(view: &SettingsTrayView) -> Connection<'_> {
    match wifi_view(view) {
        WifiView::Cable => Connection::Cable,
        WifiView::Setup { ap_ssid } => Connection::Setup(ap_ssid),
        WifiView::Idle => Connection::Wifi(view.ssid.as_deref()),
    }
}

/// The Settings screen on `category`'s page.
fn settings_tree(
    view: &SettingsTrayView,
    viewport: OverlayViewport,
    icons: icons::TrayIcons,
    intl: &Intl,
    theme: &Theme,
    category: Category,
) -> bmc_render::tree::Node {
    let connection = connection(view);
    #[expect(
        clippy::cast_precision_loss,
        reason = "surface sizes are far below f32 mantissa precision"
    )]
    let (width, height) = (viewport.width as f32, viewport.height as f32);
    SettingsScreen {
        intl,
        theme,
        width,
        height,
        category,
        categories: Category::offered(view.offers_alarms),
        icons: icons.forge,
        press: view
            .press
            .as_ref()
            .map(|(key, sample)| (key.as_str(), *sample)),
        network: NetworkPage {
            connection,
            ip: view.ip.as_deref(),
            hostname: view.hostname.as_deref(),
            hint: if view.wifi_button {
                view.reconfigure
            } else {
                ReconfigureHint::Unavailable
            },
            feedback: view.reconfigure_feedback,
        },
        system_version: view.system_version.as_deref(),
        alarms: &view.alarm_data,
        alarm_list: &view.alarm_list,
        editor: view.editor.as_ref(),
        system: &SystemView {
            icons: icons.system,
            hint: if view.show_restart {
                view.system.hint
            } else {
                RestartHint::Unavailable
            },
            ..view.system.clone()
        },
    }
    .view()
}

pub fn render_settings_tray(
    renderer: &mut dyn Renderer,
    viewport: OverlayViewport,
    state: &mut SettingsTrayRenderState,
    view: &SettingsTrayView,
    intl: &Intl,
    frame: OverlayFrame,
) -> RenderOutcome {
    let icons = *state
        .icons
        .get_or_insert_with(|| icons::register_icons(renderer, viewport));

    let pressed = view
        .pressed_key
        .as_deref()
        .or_else(|| PRESSABLE.iter().copied().find(|k| state.tree.is_pressed(k)));

    let build = || tray_tree(view, viewport, icons, intl, pressed);

    match state
        .tree
        .render(frame, viewport.size(), renderer, intl, build)
    {
        Ok(tree_frame) => tree_frame.outcome(),
        Err(err) => {
            tracing::error!("settings-tray tree render failed: {err}");
            RenderOutcome::default()
        }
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

    #[test]
    fn a_deck_without_wifi_setup_draws_reconfigure_unavailable() {
        let now = Instant::now();
        let mut overlay = SettingsTrayOverlay::new(None, now);
        overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
            brightness: true,
            sound: true,
            wifi_setup: false,
            alarms: false,
        });
        overlay.screen = Screen::Settings(Category::Network);
        let mut frame = bmc_render::renderer::test_support::ShapingRecorder::new(1_280.0, 480.0);
        let viewport = OverlayViewport::rectangular(1_280, 480);
        let _ = overlay.render(&mut frame, viewport, &english(), FrameKind::Fresh);
        assert!(
            frame
                .paragraphs
                .iter()
                .any(|paragraph| paragraph.text == "Not available on this Deck")
        );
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

        let settings = "Settings";
        assert!(english.contains(&settings), "{english:?}");
        assert!(
            !chinese.contains(&settings) && chinese.len() == english.len(),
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

/// A BMM101-sized tray with every control, one frame drawn, and a finger just put down on Restart.
#[cfg(test)]
fn tray_pressing_restart() -> (SettingsTrayOverlay, OverlayViewport) {
    tray_pressing("Restart")
}

/// A BMM101-sized tray with every control, one frame drawn, and a finger just put down
/// on the button captioned `caption`.
#[cfg(test)]
fn tray_pressing(caption: &str) -> (SettingsTrayOverlay, OverlayViewport) {
    use bmc_render::renderer::test_support::ShapingRecorder;

    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    overlay.env = Box::new(NoNetworkEnv);
    overlay.caps = Some(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
        alarms: true,
    });
    let viewport = OverlayViewport::rectangular(480, 320);
    // Hit regions are the previous frame's, so a touch needs one frame drawn before it.
    let mut warm_up = ShapingRecorder::new(480.0, 320.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let label = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == caption)
        .unwrap_or_else(|| panic!("BUG: the BMM101 tray captions a button {caption:?}"));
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
            matches!(overlay.restart, RestartState::Holding { .. }),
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
        o.apply_input(
            TrayInput {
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
        overlay.volume = 50;
        let drag = |fraction| TrayInput {
            volume_drag: Some(fraction),
            ..Default::default()
        };
        overlay.apply_input(drag(0.3), t0);
        overlay.apply_input(drag(0.2), t0);
        overlay.apply_input(volume_up(), t0);
        let stepped = overlay.volume;
        let _ = overlay.tick(t0 + VOLUME_SEND_INTERVAL);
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
        overlay.brightness = 50;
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
            overlay.apply_input(brightness_drag(fraction), t0 + FRAME * frame);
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
        overlay.apply_input(brightness_drag(0.5), t0);
        overlay.apply_input(brightness_drag(0.55), t0 + FRAME);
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
        overlay.apply_input(brightness_drag(0.0), t0);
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
        overlay.apply_input(brightness_drag(1.0), t0);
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
        overlay.apply_input(volume_up(), t0);
        let t1 = t0 + Duration::from_millis(300);
        overlay.apply_input(volume_up(), t1);
        let t2 = t1 + Duration::from_millis(300);
        overlay.apply_input(volume_up(), t2);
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
        let brightness_up = || TrayInput {
            brightness_step: Some(Step::Up),
            ..Default::default()
        };
        overlay.apply_input(brightness_up(), t0);
        let t1 = t0 + Duration::from_millis(300);
        overlay.apply_input(brightness_up(), t1);
        let t2 = t1 + Duration::from_millis(300);
        overlay.apply_input(brightness_up(), t2);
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
        overlay.apply_input(volume_up(), now);
        overlay.apply_input(
            TrayInput {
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
            matches!(overlay.restart, RestartState::Holding { .. }),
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
            alarms: true,
        });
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
}

/// The slider driven through real frames: the touch events queue on the tree,
/// and the resolve before the next frame reports what the finger did.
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
    ) -> (TrayInput, ShapingRecorder) {
        let input = TrayInput::from_touches(&state.tree.resolve_input());
        let mut recorder = ShapingRecorder::new(480.0, 320.0);
        let english = english();
        let _ = render_settings_tray(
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
        (input, recorder)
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

#[cfg(test)]
mod settings_tests {
    use bmc_render::renderer::test_support::ShapingRecorder;
    use bmc_render::ui::TouchHit;

    use super::*;

    const DECK_CAPS: bmc_system_overlay::SettingsCaps = bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
        alarms: true,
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

    fn alarm() -> SettingsAlarm {
        SettingsAlarm {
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
            fn snapshot_if_changed(
                &self,
                _seen: Option<SnapshotVersion>,
            ) -> Option<VersionedSnapshot> {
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
    fn the_clock_settings_reach_the_view() {
        let t0 = Instant::now();
        let mut overlay = overlay(t0);
        overlay.on_time_system(false);
        overlay.on_utc_offset(3_600);
        let data = overlay.view(t0, &english()).alarm_data;
        assert_eq!(data.clock, HourFormat::H12);
        assert_eq!(data.utc_offset, Some(3_600));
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
        overlay.volume = 40;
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
        let mut overlay = overlay(t0);
        overlay.on_capabilities(bmc_system_overlay::SettingsCaps {
            alarms: false,
            ..DECK_CAPS
        });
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
                overlay.view(at, &english()).reconfigure_feedback.ring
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
        assert!(feedback.ring.is_some(), "the ring drains from where it was");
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
        assert!(feedback.ring.is_some(), "the ring drains from where it was");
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
    fn a_dismiss_drops_the_ring_of_a_live_hold() {
        let t0 = Instant::now();
        let mut overlay = in_settings(t0);
        nav(&mut overlay, Nav::Category(Category::System), t0);
        overlay
            .restart_motion
            .start(crate::RESTART_HOLD_LENGTH, overlay.motion_clock.at(t0));
        overlay.begin_dismiss();
        let later = overlay.motion_clock.at(t0 + Duration::from_secs(1));
        overlay.restart_motion.settle(later);
        assert_eq!(overlay.restart_motion.feedback(later).ring, None);
    }
}
