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

mod alarm_editor;
mod alarm_list;
mod alarms;
mod dismiss;
mod fsm;
mod icons;
mod motion;
mod scenes;
mod slide;
mod slider_value;
mod tree;
pub mod ui;

use std::net::Ipv4Addr;
use std::time::{Duration, Instant, SystemTime};

use crate::ui::settings::clock::HourFormat;
use bmc_intl::{Intl, format_lazy};
use bmc_render::renderer::Renderer;
use bmc_shared_utils::typography::NARROW_NBSP;
use bmc_system_overlay::{
    AlarmManagementRequest, AlarmResult, Anchor, DraftRing, FrameKind, InputRegion,
    InstalledWidget, Layer, LayerConfig, Layering, ListedAlarm, ListedScene, NextFrame,
    OverlayFrame, OverlayViewport, PlatformCaps, RenderOutcome, RestartDeclined, SURFACE_LAYERING,
    SceneManagementRequest, SceneResult, ScreenEdge, SettingsRequest, SlotGrid, SnapshotVersion,
    SystemOverlay, TickOutcome, TimeSystem, TouchEvent, TouchInput, TreeUi, VersionedSnapshot,
};

pub use crate::alarm_editor::Draft;
use crate::dismiss::Pt;
use crate::fsm::{ButtonState, FsmAction, RestartAction, RestartState};
pub use crate::motion::PressedControl;
use crate::motion::{MotionClock, Press};
use crate::slide::{Slide, TouchTrack};
use crate::slider_value::SliderValue;
pub use crate::tree::render_settings_tray;
use crate::ui::settings::RequestView;
use crate::ui::settings::alarms::editor::EditorView;
use crate::ui::settings::alarms::{AlarmData, AlarmListView};
use crate::ui::settings::confirm::{self, ConfirmView, Question};
use crate::ui::settings::system::RestartHint;
use crate::ui::settings::{Category, ReconfigureHint, Screen};
use crate::ui::{TrayLayout, WifiView};

/// Idle wake cadence for re-reading the connectivity snapshot while up.
const NETWORK_REFRESH: Duration = Duration::from_secs(2);

/// Idle period after which the main page auto-dismisses.
const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(15);

/// Idle period after which any other screen auto-dismisses:
/// long enough to read a page or set an alarm in peace.
const SETTINGS_INACTIVITY_TIMEOUT: Duration = Duration::from_mins(10);

/// How long the night tile shows the state it was turned to before bmc confirms it;
/// no answer by then, and it shows what bmc last said.
const NIGHT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// A request that answers within this long never shows that it is waiting.
const PENDING_SHOWS_AFTER: Duration = Duration::from_millis(300);

/// How long a question's confirming button ignores taps after it opens:
/// it can cover the row that asked, where a double tap's second tap would answer it unread.
const CONFIRM_ARMS_AFTER: Duration = Duration::from_millis(400);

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NightModeView {
    pub active: bool,
    /// When the current state ends, as display text in the device language;
    /// `None` while night mode is disabled.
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
    /// Whether the device has alarms to manage, which gives Settings its Alarms category.
    pub offers_alarms: bool,
    pub alarm_data: AlarmData,
    pub alarm_list: AlarmListView,
    /// The alarm editor, while it is open.
    pub editor: Option<EditorView>,
    pub scenes: crate::ui::settings::scenes::SceneData,
    pub restart: RestartHint,
    /// The product's name as the compositor gives it, such as "Braiins Deck".
    pub product_name: Option<String>,
    /// The control under the finger and its ripple.
    pub press: Option<PressedControl>,
    /// The slider under the finger.
    pub dragging: Option<ui::main_page::MainSlider>,
    /// The night tile has waited for bmc long enough to say so.
    pub night_pending: bool,
    pub reconfigure: ReconfigureHint,
    /// The question open over a Settings page.
    pub confirm: Option<ConfirmView>,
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
            scenes: crate::ui::settings::scenes::SceneData {
                scenes: Some(Vec::new()),
                ..crate::ui::settings::scenes::SceneData::default()
            },
            restart: RestartHint::default(),
            product_name: None,
            press: None,
            dragging: None,
            night_pending: false,
            reconfigure: ReconfigureHint::Rest,
            confirm: None,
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
    icons: icons::IconCache,
}

impl SettingsTrayRenderState {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            tree: TreeUi::new(now),
            icons: icons::IconCache::default(),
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
    pub ask: Option<Ask>,
}

/// A tap on a Settings row that asks before it acts, or on the question it asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    Open(Question),
    Confirm,
    Cancel,
}

impl Ask {
    fn from_touches(touches: &TouchInput) -> Option<Self> {
        let (key, _) = touches.click.as_ref()?;
        match key.as_str() {
            ui::settings::system::RESTART_KEY => Some(Self::Open(Question::Restart)),
            ui::settings::RECONFIGURE_KEY => Some(Self::Open(Question::ReconfigureWifi)),
            confirm::CONFIRM_KEY => Some(Self::Confirm),
            confirm::CANCEL_KEY | confirm::OUTSIDE_KEY => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// A Settings question open over its page.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenQuestion {
    question: Question,
    outcome: Outcome,
    opened: Instant,
}

/// What became of the request an open question confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Asking,
    /// The request went out at `since` and its state machine has not settled it yet.
    Sent {
        since: Instant,
    },
    /// It failed, with bmc's refusal if it gave one.
    /// Unlike the row's hint, the question keeps it until it closes.
    Failed(Option<RestartDeclined>),
}

/// The restart's state machine, with bmc's refusal for as long as its failure shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Restart {
    pub(crate) fsm: RestartState,
    declined: Option<RestartDeclined>,
}

impl Restart {
    fn tick(&mut self, pressed: bool, now: Instant) -> RestartAction {
        let action = self.fsm.tick(pressed, now);
        if !self.fsm.shows_message() {
            self.declined = None;
        }
        action
    }

    /// Confirms the restart; one that goes out drops the refusal of the one before.
    fn confirm(&mut self, now: Instant) -> RestartAction {
        let action = self.fsm.confirm(now);
        if action == RestartAction::SendRestart {
            self.declined = None;
        }
        action
    }

    fn on_declined(&mut self, reason: RestartDeclined, now: Instant) {
        self.fsm.on_declined(now);
        self.declined = Some(reason);
    }

    fn declined(&self) -> Option<&RestartDeclined> {
        self.declined.as_ref()
    }
}

/// A decline's sentence in `intl`'s language, or `None` for a reason the tray has no words for.
pub(crate) fn declined_words(declined: &RestartDeclined, intl: &Intl) -> Option<String> {
    match declined {
        RestartDeclined::Reason(reason) => Some(format_lazy(intl, &reason.sentence())),
        RestartDeclined::Worded(sentence) => Some(sentence.clone()),
        RestartDeclined::Unknown => None,
    }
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
            close_tapped: touches.click(ui::CLOSE_KEY).is_some()
                || touches.click(ui::main_page::CONTINUE_SETUP_KEY).is_some(),
            nav: Nav::from_touches(touches),
            ask: Ask::from_touches(touches),
        }
    }
}

/// Step size for the ± volume/brightness buttons, matching the stable tray.
const STEP: u8 = 10;

fn step_value(current: u8, step: Step, min: u8, max: u8) -> u8 {
    match step {
        Step::Up => current.saturating_add(STEP).min(max),
        Step::Down => current.saturating_sub(STEP).max(min),
    }
}

/// The night state a tap asked for, until bmc reports it.
#[derive(Debug, Clone, Copy)]
struct NightRequest {
    active: bool,
    since: Instant,
}

#[expect(missing_debug_implementations, reason = "TreeUi is not Debug")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a distinct single-bit latch with no natural enum pairing"
)]
pub struct SettingsTrayOverlay {
    brightness: SliderValue,
    volume: SliderValue,
    night_request: Option<NightRequest>,
    /// The slider under the finger.
    dragging: Option<ui::main_page::MainSlider>,
    /// Latest night-mode state from the `night_mode` event; the Deck's page shows `night_request` over it.
    night_active: bool,
    /// When the current state ends, from the `night_mode` event;
    /// `None` while night mode is disabled or not yet reported.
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

    restart: Restart,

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

    /// Whether the device has alarms to manage.
    alarms_offered: bool,

    pending_requests: Vec<SettingsRequest>,
    pending_alarm_requests: Vec<AlarmManagementRequest>,
    pending_scene_requests: Vec<SceneManagementRequest>,

    screen: Screen,
    product_name: Option<String>,
    alarm_data: AlarmData,
    alarms: alarms::Alarms,
    /// `None` until the first list arrives.
    scene_list: Option<Vec<ListedScene>>,
    /// The installed widgets as bmc last listed them.
    installed_widgets: Option<Vec<InstalledWidget>>,
    /// How many more widgets the Deck can run, as bmc last said.
    widget_room: Option<usize>,
    /// The grid a combined scene is laid out on, which the compositor sends ahead of any list.
    slot_grid: Option<SlotGrid>,
    scenes: scenes::Scenes,
    /// When the alarm screens next change with time alone, so a tick then repaints them.
    alarm_edge: Option<Instant>,
    press: Option<Press>,
    motion_clock: MotionClock,
    question: Option<OpenQuestion>,
    /// The Reconfigure Wi-Fi hint the last frame drew, so a tick sees when it is out of date.
    drawn_reconfigure: ReconfigureHint,
    /// Whether the last frame drew the night tile waiting.
    drawn_night_pending: bool,
    /// The Restart hint the last frame drew, so a tick sees when it is out of date.
    drawn_restart: RestartHint,
    /// The layout the last frame drew, `None` before the first one.
    drawn_layout: Option<TrayLayout>,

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
            brightness: SliderValue::new(50, now),
            volume: SliderValue::new(50, now),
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
            restart: Restart::default(),
            render_state: SettingsTrayRenderState::new(now),
            touch_track: None,
            last_interaction: now,
            dismissing: false,
            content_dirty: true,
            slide: Slide::default(),
            caps: None,
            alarms_offered: false,
            pending_requests: Vec::new(),
            pending_alarm_requests: Vec::new(),
            pending_scene_requests: Vec::new(),
            screen: Screen::Main,
            product_name: None,
            alarm_data: AlarmData::default(),
            alarms: alarms::Alarms::new(now),
            scene_list: None,
            slot_grid: None,
            installed_widgets: None,
            widget_room: None,
            scenes: scenes::Scenes::default(),
            alarm_edge: None,
            press: None,
            motion_clock: MotionClock::new(now),
            question: None,
            drawn_reconfigure: ReconfigureHint::Rest,
            drawn_night_pending: false,
            drawn_restart: RestartHint::Rest,
            drawn_layout: None,
            env: Box::new(OsEnv),
        }
    }

    #[must_use]
    fn view(&self, now: Instant, intl: &Intl) -> SettingsTrayView {
        let mut view = SettingsTrayView::resting();
        view.brightness = self.brightness.value;
        view.volume = self.volume.value;
        view.night_mode = Some(NightModeView {
            active: self
                .night_request
                .map_or(self.night_active, |request| request.active),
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
            .is_some_and(|request| now >= request.since + PENDING_SHOWS_AFTER);
        view.product_name.clone_from(&self.product_name);
        view.offers_alarms = self.alarms_offered;
        view.alarm_list = self.alarms.list_view(now);
        view.editor = self.alarms.editor_view(now);
        view.scenes = crate::ui::settings::scenes::SceneData {
            scenes: self.scene_list.clone(),
            installed: self.installed_widgets.clone(),
            widget_room: self.widget_room,
            list: self.scenes.view(),
            editor: self.scenes.editor_view(),
        };
        view.alarm_data = AlarmData {
            now: self.env.wall_clock(),
            draft_ring: self.alarms.draft_ring(now),
            ..self.alarm_data.clone()
        };
        let motion_now = self.motion_clock.at(now);
        view.press = self.press.as_ref().and_then(|press| {
            let ripple = press.ripple.sample(motion_now)?;
            Some(PressedControl {
                key: press.key.clone(),
                ripple,
            })
        });
        view.reconfigure = self.reconfigure_hint(now);
        view.restart = self.restart_hint(now);
        view.confirm = self.question.as_ref().map(|open| ConfirmView {
            question: open.question,
            answer: match &open.outcome {
                Outcome::Sent { since } if now >= *since + PENDING_SHOWS_AFTER => {
                    RequestView::Pending
                }
                Outcome::Asking | Outcome::Sent { .. } => RequestView::Idle,
                Outcome::Failed(declined) => RequestView::Failed(
                    declined
                        .as_ref()
                        .and_then(|declined| declined_words(declined, intl)),
                ),
            },
        });
        view.with_caps(self.caps)
    }

    /// What the Restart row's hint says at `now`.
    fn restart_hint(&self, now: Instant) -> RestartHint {
        match self.restart.fsm {
            RestartState::Pending { since } if now >= since + PENDING_SHOWS_AFTER => {
                RestartHint::Restarting
            }
            RestartState::Holding { .. }
            | RestartState::Pending { .. }
            | RestartState::Idle {
                message_since: None,
            } => RestartHint::Rest,
            RestartState::Idle {
                message_since: Some(_),
            }
            | RestartState::Cooldown { .. } => match self.restart.declined() {
                Some(declined @ (RestartDeclined::Reason(_) | RestartDeclined::Worded(_))) => {
                    RestartHint::Declined(declined.clone())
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
            ButtonState::Pending { since } if now >= since + PENDING_SHOWS_AFTER => {
                ReconfigureHint::Starting
            }
            ButtonState::Idle {
                error_since: Some(_),
            } => ReconfigureHint::Failed,
            ButtonState::Holding { .. }
            | ButtonState::Pending { .. }
            | ButtonState::Idle { error_since: None } => ReconfigureHint::Rest,
        }
    }

    /// Drops the press feedback that has settled by `now`,
    /// and follows the touches resolved for its frame.
    fn advance_motion(&mut self, touches: &TouchInput, now: Instant) {
        let now = self.motion_clock.at(now);
        self.dragging = ui::main_page::MainSlider::ALL
            .into_iter()
            .find(|slider| touches.held(slider.key()).is_some());
        Press::track(&mut self.press, touches, now);
        if self
            .press
            .as_ref()
            .is_some_and(|press| press.ripple.sample(now).is_none())
        {
            self.press = None;
        }
    }

    /// Lets go of every ripple: only the Deck's layout draws them,
    /// and elsewhere they would rebuild every frame for nothing.
    fn drop_motion(&mut self) {
        self.press = None;
        self.dragging = None;
    }

    /// Whether the press feedback still moves, so each frame must be built anew.
    fn motion_moving(&self, now: Instant) -> bool {
        let now = self.motion_clock.at(now);
        self.press
            .as_ref()
            .is_some_and(|press| press.ripple.moving(now))
    }

    /// Opens, confirms or cancels a Settings question.
    fn on_ask(&mut self, ask: Ask, now: Instant) {
        match ask {
            Ask::Open(question) => {
                let answers = match question {
                    Question::Restart => self.restart_answers(),
                    Question::ReconfigureWifi => self.reconfigure_answers(),
                };
                if answers {
                    self.question = Some(OpenQuestion {
                        question,
                        outcome: Outcome::Asking,
                        opened: now,
                    });
                }
            }
            Ask::Confirm => {
                let Some(open) = self.question.as_mut() else {
                    return;
                };
                if now.saturating_duration_since(open.opened) < CONFIRM_ARMS_AFTER {
                    return;
                }
                let request = match open.question {
                    Question::Restart => (self.restart.confirm(now) == RestartAction::SendRestart)
                        .then_some(SettingsRequest::Restart),
                    Question::ReconfigureWifi => (self.button.confirm(now)
                        == FsmAction::SendReconfigure)
                        .then_some(SettingsRequest::ReconfigureWifi),
                };
                if let Some(request) = request {
                    self.pending_requests.push(request);
                    open.outcome = Outcome::Sent { since: now };
                }
            }
            Ask::Cancel => self.question = None,
        }
        self.content_dirty = true;
    }

    /// Follows the request an open question confirmed: setup that started takes the question away,
    /// a failure stays in it, and a request its state machine dropped lets it ask again.
    fn follow_question(&mut self) {
        let setup_running = self.setup_running() || self.button == ButtonState::Active;
        let Some(open) = self.question.as_mut() else {
            return;
        };
        if open.question == Question::ReconfigureWifi && setup_running {
            self.question = None;
            self.content_dirty = true;
            return;
        }
        if !matches!(open.outcome, Outcome::Sent { .. }) {
            return;
        }
        // Each question takes its failure from its own state machine:
        // only the restart's carries bmc's refusal.
        open.outcome = match open.question {
            Question::Restart => match self.restart.fsm {
                RestartState::Pending { .. } => return,
                RestartState::Idle {
                    message_since: Some(_),
                }
                | RestartState::Cooldown { .. } => {
                    Outcome::Failed(self.restart.declined().cloned())
                }
                RestartState::Idle {
                    message_since: None,
                }
                | RestartState::Holding { .. } => Outcome::Asking,
            },
            Question::ReconfigureWifi => match self.button {
                ButtonState::Pending { .. } => return,
                ButtonState::Idle {
                    error_since: Some(_),
                } => Outcome::Failed(None),
                ButtonState::Idle { error_since: None }
                | ButtonState::Holding { .. }
                | ButtonState::Active => Outcome::Asking,
            },
        };
        self.content_dirty = true;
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

    /// The action the notice reports on, and its phase; Restart wins a tie.
    /// The small layouts' holds can't tie, one key being pressed at a time,
    /// but the Deck's questions can: a restart still out after its question was cancelled,
    /// then a Wi-Fi setup confirmed.
    fn notice(&self, now: Instant) -> Option<(ui::Action, ui::Phase)> {
        self.restart
            .fsm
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
                .then(|| declined_words(self.restart.declined()?, intl))
                .flatten(),
        })
    }

    /// Advance both hold FSMs from the tree's press state, queue the
    /// request each one confirms, and follow the open question.
    fn advance_buttons(&mut self, now: Instant) {
        let reconfig_pressed =
            self.reconfigure_answers() && self.render_state.tree.is_pressed(ui::WIFI_RECONFIG_KEY);
        let prev = self.button;
        if self.button.tick(reconfig_pressed, now) == FsmAction::SendReconfigure {
            self.pending_requests.push(SettingsRequest::ReconfigureWifi);
        }
        if self.button != prev {
            self.content_dirty = true;
        }

        let tree = &self.render_state.tree;
        let restart_pressed = self.restart_offered() && tree.is_pressed(ui::RESTART_KEY);
        let prev_restart = self.restart.clone();
        if self.restart.tick(restart_pressed, now) == RestartAction::SendRestart {
            self.pending_requests.push(SettingsRequest::Restart);
        }
        if self.restart != prev_restart {
            self.content_dirty = true;
        }
        self.follow_question();
    }

    /// [`SystemOverlay::on_volume`] with an explicit `now`, so tests drive
    /// the settle window deterministically.
    fn on_volume_at(&mut self, value: u8, now: Instant) {
        if self.volume.on_report(value, now) {
            self.content_dirty = true;
        }
    }

    /// [`SystemOverlay::on_brightness`] with an explicit `now`, so tests
    /// drive the settle window deterministically.
    fn on_brightness_at(&mut self, value: u8, now: Instant) {
        if self.brightness.on_report(value, now) {
            self.content_dirty = true;
        }
    }

    /// [`SystemOverlay::on_touch`] with an explicit `now`, so tests drive the
    /// inactivity timer on one injected timeline.
    fn on_touch_at(&mut self, event: TouchEvent, now: Instant) {
        // Whatever stop the finger left the slider on goes out with it.
        if matches!(event, TouchEvent::Up { .. } | TouchEvent::Cancel) {
            let brightness = self.brightness.send(now);
            let volume = self.volume.send(now);
            self.request_sliders(brightness, volume);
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

    /// Queue the requests the sliders' values make, if any.
    fn request_sliders(&mut self, brightness: Option<u8>, volume: Option<u8>) {
        self.pending_requests.extend(
            brightness
                .map(SettingsRequest::SetBrightness)
                .into_iter()
                .chain(volume.map(SettingsRequest::SetVolume)),
        );
    }

    /// Apply the touches resolved for the next frame to overlay state, before it is built,
    /// and queue the resulting requests.
    fn apply_input(&mut self, input: TrayInput, now: Instant) {
        if let Some(step) = input.brightness_step {
            let b = step_value(self.brightness.value, step, ui::MIN_BRIGHTNESS, 100);
            self.brightness.take(b, now);
            let sent = self.brightness.send(now);
            self.request_sliders(sent, None);
        }
        // A held finger reports a position every frame; only a new stop is
        // taken, and the request for it is throttled.
        if let Some(fraction) = input.brightness_drag {
            let b = ui::brightness_from_fraction(fraction);
            if b != self.brightness.value {
                self.brightness.take(b, now);
                let sent = self.brightness.send_when_due(now);
                self.request_sliders(sent, None);
            }
        }
        if let Some(step) = input.volume_step {
            let v = step_value(self.volume.value, step, 0, 100);
            self.volume.take(v, now);
            let sent = self.volume.send(now);
            self.request_sliders(None, sent);
        }
        if let Some(fraction) = input.volume_drag {
            let v = ui::volume_from_fraction(fraction);
            if v != self.volume.value {
                self.volume.take(v, now);
                let sent = self.volume.send_when_due(now);
                self.request_sliders(None, sent);
            }
        }
        if input.night_mode_tapped {
            self.pending_requests.push(SettingsRequest::ToggleNightMode);
        }
        // The BMM layouts show only what bmc reports.
        if input.night_mode_tapped && self.draws_deck_pages() {
            let shown = self
                .night_request
                .map_or(self.night_active, |request| request.active);
            self.night_request = Some(NightRequest {
                active: !shown,
                since: now,
            });
        }
        if let Some(ask) = input.ask {
            self.on_ask(ask, now);
        }
        if input.close_tapped {
            self.begin_dismiss();
        }
        if let Some(nav) = input.nav {
            self.question = None;
            self.screen = match nav {
                Nav::OpenSettings => {
                    match Category::offered(self.alarms_offered, self.scene_list.is_some()).first()
                    {
                        Some(&category) => Screen::Settings(category),
                        None => Screen::Main,
                    }
                }
                Nav::Back => Screen::Main,
                Nav::Category(category) => Screen::Settings(category),
            };
            if self.screen == Screen::Settings(Category::Scenes) {
                self.scenes.open(self.scene_list.as_deref());
                self.pending_scene_requests
                    .push(SceneManagementRequest::List);
            }
        }
    }

    /// Mark the content dirty where the screen on show moved on with time alone:
    /// a wait that shows only once it is long, a result that clears, an alarm's "in …".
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
        if self.alarms_offered {
            self.alarms.tick(now);
            self.ask_draft_ring(now);
        }
        if self.alarm_edge.is_some_and(|edge| now >= edge) {
            self.content_dirty = true;
        }
        let shown = (self.scenes.view(), self.scenes.editor_view());
        self.scenes.tick(now);
        if (self.scenes.view(), self.scenes.editor_view()) != shown {
            self.content_dirty = true;
        }
        self.alarm_edge = self
            .alarms_offered
            .then(|| {
                self.alarms.next_change(
                    now,
                    self.env.wall_clock(),
                    self.screen == Screen::Settings(Category::Alarms),
                )
            })
            .flatten();
    }

    /// Queue the question when the open editor's draft would ring, if bmc has not said.
    fn ask_draft_ring(&mut self, now: Instant) {
        let question = self.alarms.ask_draft_ring(now, self.env.wall_clock());
        self.pending_alarm_requests.extend(question);
    }

    /// Queue what a tap on the scene list or its editor asks for.
    fn tap_scenes(&mut self, key: &str, now: Instant) {
        let Some(grid) = self.slot_grid else {
            tracing::warn!("a tap on the scenes before the compositor sent the slot grid");
            return;
        };
        let scenes = self.scene_list.as_deref().unwrap_or_default();
        let installed = self.installed_widgets.as_deref().unwrap_or_default();
        let shown = (self.scenes.view(), self.scenes.editor_view());
        let request = self
            .scenes
            .tap(key, scenes, installed, self.widget_room, grid, now);
        if (self.scenes.view(), self.scenes.editor_view()) != shown {
            self.content_dirty = true;
        }
        let Some(request) = request else {
            return;
        };
        self.pending_scene_requests.push(request);
    }

    /// Whether this Deck can start Wi-Fi setup from the tray.
    fn reconfigure_offered(&self) -> bool {
        self.caps.is_some_and(|caps| caps.wifi_setup)
    }

    /// Whether the compositor takes a restart request: every v2 one does.
    fn restart_offered(&self) -> bool {
        self.caps.is_some()
    }

    /// Whether Reconfigure Wi-Fi would act, held or asked: setup is offered, and neither starting nor running already.
    fn reconfigure_answers(&self) -> bool {
        self.reconfigure_offered()
            && !self.setup_running()
            && !matches!(self.button, ButtonState::Pending { .. })
    }

    /// Whether Restart would act, held or asked: the compositor takes it, and no restart is on its way.
    fn restart_answers(&self) -> bool {
        self.restart_offered()
            && !matches!(
                self.restart.fsm,
                RestartState::Pending { .. } | RestartState::Cooldown { .. }
            )
    }

    /// Whether the last frame drew the Deck's pages rather than a BMM layout.
    fn draws_deck_pages(&self) -> bool {
        self.drawn_layout == Some(TrayLayout::Deck)
    }

    /// Whether Wi-Fi setup is up and its network shows.
    /// The setup network says so, as the button's state forgets it on a reveal.
    /// A setup a cable parked shows the cable instead, so Reconfigure can start it again.
    fn setup_running(&self) -> bool {
        self.setup_ssid.is_some() && !self.cable.hides_setup()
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
        if matches!(self.restart.fsm, RestartState::Holding { .. }) {
            self.restart = Restart::default();
            self.content_dirty = true;
        }
        self.question = None;
        // A ripple would rebuild every frame of a slide that only needs moving.
        self.press = None;
    }

    /// When a hold FSM next changes on its own: a hold completing,
    /// a request timing out, or a failure message clearing.
    fn next_fsm_edge(&self) -> Option<Instant> {
        [self.button.next_edge(), self.restart.fsm.next_edge()]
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

    /// Widgets need not render under the Deck's pages, which paint every pixel of the screen.
    /// The compositor counts the cover only once the slide leaves no gap at the screen's edge.
    fn covers_scene(&self) -> bool {
        self.draws_deck_pages()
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

    fn on_platform_product_name(&mut self, name: &str) {
        if self.product_name.as_deref() != Some(name) {
            self.product_name = Some(name.to_owned());
            self.content_dirty = true;
        }
    }

    fn on_reveal(&mut self) {
        let now = Instant::now();
        if self.button != ButtonState::default() || self.restart != Restart::default() {
            self.content_dirty = true;
        }
        self.button = ButtonState::default();
        self.restart = Restart::default();
        self.touch_track = None;
        self.dismissing = false;
        self.last_interaction = now;
        if self.screen != Screen::Main {
            self.content_dirty = true;
        }
        self.screen = Screen::Main;
        self.alarms.start_over();
        self.scenes.start_over();
        self.press = None;
        self.question = None;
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
            .is_some_and(|request| request.active == active)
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
        self.restart.on_declined(reason, now);
        self.follow_question();
        self.content_dirty = true;
    }

    fn uses_alarm_management(&self) -> bool {
        true
    }

    fn on_alarm_management_offered(&mut self) {
        self.alarms_offered = true;
        self.content_dirty = true;
    }

    fn on_time_system(&mut self, system: TimeSystem) {
        let Some(clock) = HourFormat::from_wire(system) else {
            tracing::warn!(?system, "ignoring a clock the tray does not know");
            return;
        };
        if self.alarm_data.clock != clock {
            self.alarm_data.clock = clock;
            self.content_dirty = true;
        }
    }

    /// The next frame asks bmc again when an open editor's draft rings.
    fn on_time_zone(&mut self, _name: &str) {
        self.alarms.on_time_zone();
        self.content_dirty = true;
    }

    fn on_alarms(&mut self, alarms: &[ListedAlarm]) {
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
        let undo = self.alarms.on_result(&result, alarms, Instant::now());
        self.pending_alarm_requests.extend(undo);
        self.content_dirty = true;
    }

    fn on_draft_ring(&mut self, answer: DraftRing) {
        self.alarms.on_draft_ring(answer);
        self.content_dirty = true;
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
        self.follow_question();
        self.content_dirty = true;
    }

    fn on_touch(&mut self, event: TouchEvent) {
        self.on_touch_at(event, Instant::now());
    }

    fn tick(&mut self, now: Instant) -> TickOutcome {
        self.refresh_network();
        let brightness = self.brightness.send_when_due(now);
        let volume = self.volume.send_when_due(now);
        self.request_sliders(brightness, volume);
        if self
            .night_request
            .is_some_and(|request| now >= request.since + NIGHT_REQUEST_TIMEOUT)
        {
            self.night_request = None;
            self.content_dirty = true;
        }
        if self.night_request.is_some_and(|request| {
            now >= request.since + PENDING_SHOWS_AFTER && !self.drawn_night_pending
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
        let restart_pending_shows = match self.restart.fsm {
            RestartState::Pending { since } if now < since + PENDING_SHOWS_AFTER => {
                Some(since + PENDING_SHOWS_AFTER)
            }
            RestartState::Pending { .. }
            | RestartState::Idle { .. }
            | RestartState::Holding { .. }
            | RestartState::Cooldown { .. } => None,
        };
        let night_edge = self.night_request.map(|NightRequest { since, .. }| {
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
                self.scenes.next_wake(),
            ]
            .into_iter()
            .flatten()
            .fold(now + NETWORK_REFRESH, Instant::min)
        });
        // A stop the throttle held back goes out on the tick it comes due,
        // and a still finger raises nothing to bring that tick sooner.
        let next_wake = next_wake.map(|wake| {
            [self.brightness.next_send(), self.volume.next_send()]
                .into_iter()
                .flatten()
                .fold(wake, Instant::min)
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
            until: Some(format!("10:30{NARROW_NBSP}pm")),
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
            self.pending_alarm_requests.extend(request);
            self.ask_draft_ring(now);
        }
        if self.screen == Screen::Settings(Category::Scenes)
            && self.slide.accepts_input()
            && let Some((key, _)) = touches.click.as_ref()
        {
            self.tap_scenes(key, now);
        }
        let layout = TrayLayout::from_viewport(viewport);
        match layout {
            TrayLayout::Deck => self.advance_motion(&touches, now),
            TrayLayout::Small => self.drop_motion(),
        }
        self.drawn_layout = Some(layout);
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
        // The tray draws every step of a ripple and of the alarm wheel itself,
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

    fn drain_alarm_management_requests(&mut self) -> Vec<AlarmManagementRequest> {
        std::mem::take(&mut self.pending_alarm_requests)
    }

    fn uses_scene_management(&self) -> bool {
        true
    }

    fn on_slot_grid(&mut self, grid: SlotGrid) {
        self.slot_grid = Some(grid);
    }

    fn on_scenes(&mut self, scenes: &[ListedScene]) {
        let shown = self.scenes.view();
        self.scenes.on_list(scenes);
        if self.scene_list.as_deref() != Some(scenes) || self.scenes.view() != shown {
            self.scene_list = Some(scenes.to_vec());
            self.content_dirty = true;
        }
    }

    fn on_installed_widgets(&mut self, widgets: &[InstalledWidget], widget_room: usize) {
        if self.installed_widgets.as_deref() != Some(widgets)
            || self.widget_room != Some(widget_room)
        {
            self.installed_widgets = Some(widgets.to_vec());
            self.widget_room = Some(widget_room);
            self.content_dirty = true;
        }
    }

    fn on_scene_result(&mut self, result: SceneResult) {
        let scenes = self.scene_list.as_deref().unwrap_or_default();
        self.scenes.on_result(&result, scenes, Instant::now());
        self.content_dirty = true;
    }

    fn drain_scene_management_requests(&mut self) -> Vec<SceneManagementRequest> {
        std::mem::take(&mut self.pending_scene_requests)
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

#[cfg(all(test, target_os = "linux"))]
mod static_layer_gl;
#[cfg(test)]
mod tests;
