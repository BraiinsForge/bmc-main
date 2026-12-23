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

//! EGL Compositor implementation for bmc-openwrt.

use super::scene_renderer::{Branding, touch_to_logical};
use super::{
    commands::CompositorCommand,
    device_access::{DeviceAccessConfig, RootLibinputInterface, set_libinput_debug_priority},
    frame_pacing::{FramePacing, callback_min_interval, pacing_from_env},
    lifecycle_emitter::Emission,
    protocol::DeckWidgetProtocolState,
    render::{DrmOutput, EglContext},
    scene_cycling::{
        ANIMATION_TICK, AutomaticCycling, AutomaticCyclingAction, AutomaticCyclingPhase,
        SceneCyclingRuntimeConfig,
    },
    scene_renderer::SceneRenderer,
    state::{CallbacksUpTo, ClientState, CompositorState, release_widget_buffers},
    touch_gesture::{GestureBorder, GestureConfig, GestureState, MotionActivation, TouchGesture},
    widget_tracker::{
        Direction, LifecycleState, Release, SceneTransitionTarget, SettleTarget, WidgetTracker,
    },
};
use bmc::compositor::{
    AccessPointInfo, ActiveScene, AlarmCommand, AlarmListItem, AlarmManagementCommand,
    AlarmOutcome, AlarmTicket, Compositor, CompositorError, CompositorEvent, DeclineReason,
    DeviceInfoCommand, InstalledWidgetItem, InstanceId, LedRequestStatusEvent, SceneLayout,
    SceneListItem, SceneManagementCommand, SceneOutcome, SceneTicket, SettingsCommand,
    SetupProgress, WidgetAction, WidgetInstanceKey, WidgetRegistration, WifiJoinAnswer, WifiJoinId,
    WifiScanAnswer, WifiSetupCommand,
};
use bmc::manager::BmcState;
use bmc_platform::TouchTransform;
use bmc_platform::backlight::ScreenVisibility;
use bmc_platform::linux_input::discover_touch_node;
use bmc_widget_protocol::SettingUpdate;
use smithay::backend::{
    input::{
        AbsolutePositionEvent, Device as _, InputBackend, InputEvent,
        TouchEvent as TouchEventTrait, TouchSlot,
    },
    libinput::LibinputInputBackend,
};
use smithay::reexports::{
    calloop::{
        EventLoop, Interest, LoopHandle, Mode, PostAction,
        channel::{self as calloop_channel, Event as ChannelEvent},
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    drm::control::{Device as DrmControlDevice, Event as DrmEvent},
    input as libinput,
    wayland_server::{
        Display, ListeningSocket,
        backend::{ClientId, ObjectId},
        protocol::wl_buffer::WlBuffer,
    },
};
use smithay::utils::{Logical, Point};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    num::NonZeroU64,
    os::fd::AsFd,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    thread,
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// Monotonic reference used as a frame-callback time source when no DRM
/// vblank timestamp is available (headless mode, and the pre-first-vblank
/// window on hardware). Wayland only requires monotonic ms from an
/// unspecified epoch — `Instant::elapsed` from a lazy-initialised reference
/// satisfies that without the per-call overhead of sampling a realtime
/// clock.
static COMPOSITOR_BOOT: LazyLock<Instant> = LazyLock::new(Instant::now);
use tokio::sync::{broadcast, mpsc, watch};

/// Synthetic refresh (mHz) advertised to clients in headless mode.
/// Picked to be close to the 16 ms `FRAME_CALLBACK_TICK` cadence so
/// clients that rely on the advertised rate (e.g. timing-sensitive
/// animations) don't skew against the actual callback delivery rate.
const HEADLESS_REFRESH_MHZ: i32 = 60_000;

/// Cadence at which the compositor evaluates pending frame callbacks.
///
/// At half rate, the per-widget minimum interval
/// in `CompositorState::send_frame_callbacks_for_presented_widgets`
/// decides which callbacks are eligible to fire;
/// this timer just gives the evaluator regular turns.
/// 16 ms ≈ one vblank on a 63 Hz panel — callbacks land within at most
/// one vblank of the moment the rate cap would allow them.
///
/// In headless mode the same timer also synthesises vblank-like state
/// transitions, since there is no DRM device to emit real ones.
const FRAME_CALLBACK_TICK: Duration = Duration::from_millis(16);
const TRANSITION_WARM_UP_RETRY: Duration = Duration::from_millis(16);
// Device profiling observed valid incoming renders taking up to 615 ms.
const TRANSITION_WARM_UP_TIMEOUT: Duration = Duration::from_secs(1);

/// How often, while an alarm is ringing, the loop probes for a live overlay so
/// a mid-ring overlay crash is noticed promptly (see `on_alarm_fallback_tick`).
const ALARM_FALLBACK_POLL: Duration = Duration::from_secs(1);
/// How long an alarm may ring with no live overlay before the compositor
/// auto-dismisses it — the no-overlay fallback grace. Long enough for a
/// crashed overlay to re-bind and replay before we give up on the UI.
const ALARM_FALLBACK_GRACE: Duration = Duration::from_secs(10);

/// Backoff ladder for post-startup touch-discovery retries.
///
/// Sized to cover the udev/sysfs visibility race on mdev-only OpenWrt
/// images — the panel controller can take a few seconds to finish
/// probing after the compositor starts, during which `discover_touch_node`
/// returns nothing. Five attempts totalling ~7.75 s is enough for the
/// observed worst case; past that we give up and wait for a restart.
const TOUCH_DISCOVERY_BACKOFFS: &[Duration] = &[
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// Maximum time to wait for the compositor thread to finish its EGL
/// setup and announce its Wayland socket name back to the caller of
/// `start()`. Bounded so a stuck GPU init does not hang the whole
/// control process.
const COMPOSITOR_READY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RedrawState {
    Idle,
    Queued,
    WaitingForVblank {
        redraw_queued: bool,
    },
    /// Retried on the next pass; no flip is coming meanwhile.
    RenderFailed,
}

impl RedrawState {
    fn queue(self) -> Self {
        match self {
            Self::Idle | Self::Queued | Self::RenderFailed => Self::Queued,
            Self::WaitingForVblank { .. } => Self::WaitingForVblank {
                redraw_queued: true,
            },
        }
    }

    fn on_vblank(self, flip_pending: bool) -> Self {
        if flip_pending {
            return self;
        }

        match self {
            Self::WaitingForVblank {
                redraw_queued: true,
            }
            | Self::Queued
            | Self::RenderFailed => Self::Queued,
            Self::WaitingForVblank {
                redraw_queued: false,
            }
            | Self::Idle => Self::Idle,
        }
    }

    /// Whether a flip is pending, or a render will start once it lands.
    /// Damage a commit marked since the last refresh counts too, except after a failed render,
    /// which keeps its damage and would otherwise count as coming for as long as it fails.
    fn frame_coming(self, flip_pending: bool, damage_pending: bool) -> bool {
        flip_pending
            || match self {
                Self::Queued
                | Self::WaitingForVblank {
                    redraw_queued: true,
                } => true,
                Self::Idle
                | Self::WaitingForVblank {
                    redraw_queued: false,
                } => damage_pending,
                Self::RenderFailed => false,
            }
    }

    fn on_frame_submitted() -> Self {
        Self::WaitingForVblank {
            redraw_queued: false,
        }
    }

    fn after_render(rendered: bool) -> Self {
        if rendered {
            Self::on_frame_submitted()
        } else {
            Self::RenderFailed
        }
    }
}

fn dispatch_timeout(redraw_state: RedrawState) -> Option<Duration> {
    match redraw_state {
        RedrawState::Queued => Some(Duration::ZERO),
        RedrawState::Idle | RedrawState::WaitingForVblank { .. } | RedrawState::RenderFailed => {
            None
        }
    }
}

/// Frame-callback timestamp for the current pass. Prefers the kernel-
/// delivered vblank timestamp (`CLOCK_MONOTONIC`, the actual presentation
/// time); falls back to a process-local monotonic reference for headless
/// mode and the pre-first-vblank window on hardware — Wayland only requires
/// monotonic ms from an unspecified epoch, and these two sources combined
/// satisfy that without sampling `SystemTime` (not monotonic; can jump
/// backwards on NTP adjustments).
#[expect(
    clippy::cast_possible_truncation,
    reason = "wrapping at ~49.7 days is acceptable for frame-callback time"
)]
fn frame_callback_time_ms(vblank_ms: Option<u32>) -> u32 {
    vblank_ms.unwrap_or_else(|| COMPOSITOR_BOOT.elapsed().as_millis() as u32)
}

pub struct EglCompositor {
    wayland_display: Mutex<Option<String>>,
    command_tx: calloop_channel::Sender<CompositorCommand>,
    command_channel: Mutex<Option<calloop_channel::Channel<CompositorCommand>>>,
    action_tx: mpsc::UnboundedSender<WidgetAction>,
    event_tx: broadcast::Sender<CompositorEvent>,
    /// `status_rx` is taken into the compositor thread on
    /// [`Self::start`]; `status_tx` is cloned out via
    /// [`Self::request_status_sender`].
    status_tx: mpsc::UnboundedSender<LedRequestStatusEvent>,
    status_rx: Mutex<Option<mpsc::UnboundedReceiver<LedRequestStatusEvent>>>,
    /// Latest active scene; consumers subscribe via [`Self::active_scene_watch`].
    active_scene_tx: watch::Sender<Option<ActiveScene>>,
    /// Currently connected widgets; consumers subscribe via
    /// [`Self::connected_widgets_watch`].
    connected_widgets_tx: watch::Sender<BTreeSet<InstanceId>>,
    action_rx: Mutex<Option<mpsc::UnboundedReceiver<WidgetAction>>>,
    settings_tx: mpsc::UnboundedSender<SettingsCommand>,
    settings_rx: Mutex<Option<mpsc::UnboundedReceiver<SettingsCommand>>>,
    alarm_tx: mpsc::UnboundedSender<AlarmCommand>,
    alarm_rx: Mutex<Option<mpsc::UnboundedReceiver<AlarmCommand>>>,
    alarm_management_tx: mpsc::UnboundedSender<AlarmManagementCommand>,
    scene_management_tx: mpsc::UnboundedSender<SceneManagementCommand>,
    alarm_management_rx: Mutex<Option<mpsc::UnboundedReceiver<AlarmManagementCommand>>>,
    scene_management_rx: Mutex<Option<mpsc::UnboundedReceiver<SceneManagementCommand>>>,
    wifi_setup_tx: mpsc::UnboundedSender<WifiSetupCommand>,
    wifi_setup_rx: Mutex<Option<mpsc::UnboundedReceiver<WifiSetupCommand>>>,
    device_info_tx: mpsc::UnboundedSender<DeviceInfoCommand>,
    device_info_rx: Mutex<Option<mpsc::UnboundedReceiver<DeviceInfoCommand>>>,
    thread_handle: Mutex<Option<JoinHandle<()>>>,
    device_access: DeviceAccessConfig,
    profile: bmc_platform::HardwareProfile,
    headless: bool,
    screen_visibility: Option<Arc<dyn ScreenVisibility>>,
    offers_languages: bool,
    system_version: Option<String>,
}

impl std::fmt::Debug for EglCompositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EglCompositor")
            .field("seat_name", &self.device_access.seat_name())
            .field(
                "render_node",
                &self
                    .device_access
                    .resolved_render_node()
                    .display()
                    .to_string(),
            )
            .field(
                "scanout_node",
                &self
                    .device_access
                    .resolved_scanout_node()
                    .display()
                    .to_string(),
            )
            .finish_non_exhaustive()
    }
}

impl EglCompositor {
    #[must_use]
    pub fn new(profile: bmc_platform::HardwareProfile, headless: bool) -> Self {
        Self::with_device_access_config(DeviceAccessConfig::default(), profile, headless)
    }

    #[must_use]
    pub fn with_device_paths(
        gpu_path: &str,
        display_path: &str,
        profile: bmc_platform::HardwareProfile,
        headless: bool,
    ) -> Self {
        Self::with_device_access_config(
            DeviceAccessConfig::default()
                .with_render_node(gpu_path)
                .with_scanout_node(display_path),
            profile,
            headless,
        )
    }

    #[must_use]
    pub fn with_device_access_config(
        device_access: DeviceAccessConfig,
        profile: bmc_platform::HardwareProfile,
        headless: bool,
    ) -> Self {
        let (command_tx, command_channel) = calloop_channel::channel();
        let (action_tx, action_rx) = mpsc::unbounded_channel();
        let (event_tx, _) = broadcast::channel(64);
        let (status_tx, status_rx) = mpsc::unbounded_channel();
        let (active_scene_tx, _) = watch::channel(None);
        let (connected_widgets_tx, _) = watch::channel(BTreeSet::new());
        let (settings_tx, settings_rx) = mpsc::unbounded_channel();
        let (alarm_tx, alarm_rx) = mpsc::unbounded_channel();
        let (alarm_management_tx, alarm_management_rx) = mpsc::unbounded_channel();
        let (scene_management_tx, scene_management_rx) = mpsc::unbounded_channel();
        let (wifi_setup_tx, wifi_setup_rx) = mpsc::unbounded_channel();
        let (device_info_tx, device_info_rx) = mpsc::unbounded_channel();

        Self {
            wayland_display: Mutex::new(None),
            command_tx,
            command_channel: Mutex::new(Some(command_channel)),
            action_tx,
            event_tx,
            status_tx,
            status_rx: Mutex::new(Some(status_rx)),
            active_scene_tx,
            connected_widgets_tx,
            action_rx: Mutex::new(Some(action_rx)),
            settings_tx,
            settings_rx: Mutex::new(Some(settings_rx)),
            alarm_tx,
            alarm_rx: Mutex::new(Some(alarm_rx)),
            alarm_management_tx,
            scene_management_tx,
            alarm_management_rx: Mutex::new(Some(alarm_management_rx)),
            scene_management_rx: Mutex::new(Some(scene_management_rx)),
            wifi_setup_tx,
            wifi_setup_rx: Mutex::new(Some(wifi_setup_rx)),
            device_info_tx,
            device_info_rx: Mutex::new(Some(device_info_rx)),
            thread_handle: Mutex::new(None),
            device_access,
            profile,
            headless,
            screen_visibility: None,
            offers_languages: false,
            system_version: None,
        }
    }

    /// Whether the device offers its languages to the overlays and the widgets.
    #[must_use]
    pub fn offering_languages(mut self, offers_languages: bool) -> Self {
        self.offers_languages = offers_languages;
        self
    }

    /// The system version `deck_platform_v1` tells the overlays; `None` when the device cannot tell.
    #[must_use]
    pub fn with_system_version(mut self, system_version: Option<String>) -> Self {
        self.system_version = system_version;
        self
    }

    /// Attach the panel-visibility source consulted before a touch is
    /// delivered. Leave it unset — as the tests do — and every touch counts as
    /// landing on a lit screen.
    #[must_use]
    pub fn with_screen_visibility(mut self, screen_visibility: Arc<dyn ScreenVisibility>) -> Self {
        self.screen_visibility = Some(screen_visibility);
        self
    }

    #[expect(clippy::too_many_lines)]
    #[expect(
        clippy::too_many_arguments,
        reason = "compositor bootstrap wiring; argument count stays tied to how \
                  EglCompositor decomposes its fields into the worker thread"
    )]
    fn run_compositor_loop(
        render_node: &Path,
        scanout_node: &Path,
        seat_name: &str,
        input_nodes: &[PathBuf],
        has_explicit_input_nodes: bool,
        profile: &bmc_platform::HardwareProfile,
        headless: bool,
        screen_visibility: Option<Arc<dyn ScreenVisibility>>,
        system_version: Option<String>,
        command_channel: calloop_channel::Channel<CompositorCommand>,
        action_tx: mpsc::UnboundedSender<WidgetAction>,
        event_tx: broadcast::Sender<CompositorEvent>,
        settings_tx: mpsc::UnboundedSender<SettingsCommand>,
        alarm_tx: mpsc::UnboundedSender<AlarmCommand>,
        alarm_management_tx: mpsc::UnboundedSender<AlarmManagementCommand>,
        scene_management_tx: mpsc::UnboundedSender<SceneManagementCommand>,
        wifi_setup_tx: mpsc::UnboundedSender<WifiSetupCommand>,
        device_info_tx: mpsc::UnboundedSender<DeviceInfoCommand>,
        status_rx: mpsc::UnboundedReceiver<LedRequestStatusEvent>,
        active_scene_tx: watch::Sender<Option<ActiveScene>>,
        connected_widgets_tx: watch::Sender<BTreeSet<InstanceId>>,
        runtime: &tokio::runtime::Handle,
        ready_tx: &flume::Sender<Result<String, String>>,
    ) {
        tracing::info!("Compositor thread starting (headless={})...", headless,);

        macro_rules! try_init {
            ($expr:expr, $msg:literal) => {
                match $expr {
                    Ok(v) => v,
                    Err(e) => {
                        let err = format!("{}: {}", $msg, e);
                        tracing::error!("{}", err);
                        let _ = ready_tx.send(Err(err));
                        return;
                    }
                }
            };
        }

        let frame_pacing = pacing_from_env();
        tracing::info!("Frame pacing: {frame_pacing}");

        let display_profile = &profile.display;
        let (
            scene_renderer,
            logical_width,
            logical_height,
            physical_width,
            physical_height,
            refresh_mhz,
        ) = if headless {
            (
                None,
                display_profile.logical_width,
                display_profile.logical_height,
                display_profile.visible_area.width,
                display_profile.visible_area.height,
                HEADLESS_REFRESH_MHZ,
            )
        } else {
            let egl = try_init!(
                EglContext::new(render_node),
                "Failed to initialize EGL context"
            );
            let output = try_init!(
                DrmOutput::new(scanout_node, *display_profile),
                "Failed to initialize DRM output"
            );
            let renderer = try_init!(
                SceneRenderer::new(
                    egl,
                    output,
                    display_profile,
                    Branding::for_product(profile.product),
                ),
                "Failed to initialize scene renderer"
            );
            let (lw, lh) = renderer.logical_size();
            let pw = renderer.output().width();
            let ph = renderer.output().height();
            let refresh = renderer.output().refresh_mhz();
            (Some(renderer), lw, lh, pw, ph, refresh)
        };

        tracing::info!(
            "Display configured: {}x{} logical, {}x{} physical{}",
            logical_width,
            logical_height,
            physical_width,
            physical_height,
            if headless { " [headless]" } else { "" },
        );

        let mut event_loop: EventLoop<'static, AppState> =
            try_init!(EventLoop::try_new(), "Failed to create event loop");
        let mut display: Display<CompositorState> =
            try_init!(Display::new(), "Failed to create Wayland display");
        let mut compositor_state = CompositorState::new(
            &display,
            logical_width,
            logical_height,
            physical_width,
            physical_height,
            refresh_mhz,
            seat_name,
            profile,
        );
        compositor_state.platform.system_version = system_version;
        let listening_socket = try_init!(
            ListeningSocket::bind_auto("wayland", 0..33),
            "Failed to create Wayland socket"
        );

        let Some(socket_name_os) = listening_socket.socket_name() else {
            let err = "Failed to get socket name".to_owned();
            tracing::error!("{}", err);
            let _ = ready_tx.send(Err(err));
            return;
        };
        let socket_name = socket_name_os.to_string_lossy().to_string();

        tracing::info!("Wayland socket created: {}", socket_name);

        let startup_commands = match super::startup_commands::StartupCommands::load_and_spawn(
            Path::new(super::startup_commands::SYSTEM_CONFIG_PATH),
            &socket_name,
            runtime,
        ) {
            Ok(commands) => commands,
            Err(error) => {
                tracing::error!(?error, "failed to load compositor commands");
                // Keep the upgrade path available when the system config cannot be loaded.
                super::startup_commands::StartupCommands::empty(runtime)
            }
        };

        let loop_handle = event_loop.handle();
        let poll_fd = try_init!(
            display.backend().poll_fd().try_clone_to_owned(),
            "Failed to clone display poll fd"
        );
        try_init!(
            loop_handle.insert_source(
                Generic::new(poll_fd, Interest::READ, Mode::Level),
                |_, _, state| {
                    state.display.dispatch_clients(&mut state.compositor)?;
                    Ok(PostAction::Continue)
                },
            ),
            "Failed to add display fd to event loop"
        );

        // Register command channel with calloop for event-driven command dispatch
        try_init!(
            loop_handle.insert_source(command_channel, |event, (), state| match event {
                ChannelEvent::Msg(cmd) => handle_command(state, cmd),
                ChannelEvent::Closed => {
                    tracing::info!("Command channel closed");
                    state.should_exit = true;
                }
            }),
            "Failed to add command channel to event loop"
        );

        // Signal ready to main thread
        if ready_tx.send(Ok(socket_name.clone())).is_err() {
            tracing::error!("Failed to signal ready - receiver dropped");
            return;
        }

        let mut app_state = AppState {
            display,
            compositor: compositor_state,
            scene_renderer,
            listening_socket,
            action_tx,
            event_tx,
            settings_tx,
            alarm_tx,
            alarm_management_tx,
            scene_management_tx,
            wifi_setup_tx,
            device_info_tx,
            status_rx,
            active_scene_tx,
            connected_widgets_tx,
            connected_widgets: BTreeSet::new(),
            gesture: GestureState::with_config(GestureConfig {
                screen_height: Some(f64::from(logical_height)),
                ..GestureConfig::default()
            }),
            gesture_slot: None,
            active_touch_slots: HashSet::new(),
            touch_sequence_reported: false,
            screen_visibility,
            touch_owner: TouchOwner::default(),
            touch_frame_dirty: false,
            widget_touch_position: None,
            logical_width,
            logical_height,
            touch_transform: display_profile.touch_transform,
            should_exit: false,
            redraw_state: RedrawState::Idle,
            frame_pacing,
            pending_lifecycle_emission: false,
            loop_handle: loop_handle.clone(),
            retry_libinput: None,
            touch_retry_pending: false,
            automatic_cycling: AutomaticCycling::new(
                Instant::now(),
                SceneCyclingRuntimeConfig::default(),
            ),
            pending_transition_warm_up: None,
            destinations_emptied_at: None,
            scene_cycling_timer_generation: 0,
            settle_tick_generation: 0,
            alarm_fallback_generation: 0,
            alarm_no_overlay_since: None,
            last_neighbors_suppressed: false,
            last_scene_covered: false,
            last_modal_overlays: Vec::new(),
        };
        app_state.reevaluate_automatic_cycling(Instant::now());

        // Add listening socket fd for new Wayland client connections
        match app_state.listening_socket.as_fd().try_clone_to_owned() {
            Ok(listener_fd) => {
                if let Err(e) = loop_handle.insert_source(
                    Generic::new(listener_fd, Interest::READ, Mode::Level),
                    |_, _, state| {
                        if let Ok(Some(client_stream)) = state.listening_socket.accept() {
                            if let Err(e) = state
                                .display
                                .handle()
                                .insert_client(client_stream, Arc::new(ClientState::default()))
                            {
                                tracing::error!("Failed to insert client: {e}");
                            } else {
                                tracing::info!("New Wayland client connected");
                            }
                        }
                        Ok(PostAction::Continue)
                    },
                ) {
                    tracing::error!("Failed to add listener fd to event loop: {e}");
                }
            }
            Err(e) => tracing::error!("Failed to clone listener fd: {e}"),
        }

        // Add DRM device fd for real vblank/page-flip events — HW only.
        // In headless mode the callback tick below also synthesises vblank-
        // like redraw-state transitions.
        if let Some(renderer) = &app_state.scene_renderer {
            match renderer
                .output()
                .drm()
                .device_fd()
                .as_fd()
                .try_clone_to_owned()
            {
                Ok(drm_fd) => {
                    if let Err(e) = loop_handle.insert_source(
                        Generic::new(drm_fd, Interest::READ, Mode::Level),
                        |_, _, state| {
                            let mut flipped = false;
                            if let Some(r) = &mut state.scene_renderer
                                && let Ok(events) = r.output().drm().receive_events()
                            {
                                for event in events {
                                    match event {
                                        DrmEvent::Vblank(v) => {
                                            r.output_mut().on_vblank(v.time);
                                        }
                                        DrmEvent::PageFlip(p) => {
                                            r.output_mut().on_page_flip(p.duration);
                                            flipped = true;
                                        }
                                        DrmEvent::Unknown(_) => {}
                                    }
                                }
                            }
                            if flipped {
                                state.on_page_flip();
                            }
                            Ok(PostAction::Continue)
                        },
                    ) {
                        tracing::error!("Failed to add DRM fd to event loop: {e}");
                    }
                }
                Err(e) => tracing::error!("Failed to clone DRM device fd: {e}"),
            }
        }

        // Always-on tick that evaluates pending widget frame callbacks and,
        // in headless mode, also drives the redraw state machine in place
        // of real DRM vblank events. At panel rate the page flip sends them
        // too, so the tick stands aside while a frame is in flight,
        // or it would call a widget back before its frame reaches the panel.
        // Layer-shell callbacks fire from the render path instead
        // (see the `if rendered` block and the headless branch below),
        // so they mean "consumed by a repaint", not "a timer tick elapsed".
        let callback_tick = Timer::from_duration(FRAME_CALLBACK_TICK);
        if let Err(e) = loop_handle.insert_source(callback_tick, |_, (), state| {
            if state.scene_renderer.is_none() {
                // Headless: synthesise a vblank by advancing the redraw
                // machine so Queued commits transition to Idle.
                state.refresh_redraw_state();
                if matches!(state.redraw_state, RedrawState::Queued) {
                    state.redraw_state = RedrawState::Idle;
                }
            }

            state.on_callback_tick();

            TimeoutAction::ToDuration(FRAME_CALLBACK_TICK)
        }) {
            tracing::error!("Failed to add frame-callback tick timer to event loop: {e}");
        }

        // Wire Smithay's libinput backend using a path-based context.
        //
        // Device open/close goes through RootLibinputInterface (direct open(2)
        // as root, no seatd). The OpenWrt appliance image uses `mdev`, so
        // there is no udev database for `new_with_udev` / `udev_assign_seat`
        // to enumerate — path-based libinput bypasses that entirely and adds
        // each configured evdev node explicitly. `seat_name` is retained for
        // logging / future udev-capable images; it has no runtime effect on
        // the path context itself.
        tracing::info!(
            "Initializing path-based libinput (seat='{seat_name}', {} device(s))",
            input_nodes.len(),
        );
        let libinput_context = libinput::Libinput::new_from_path(RootLibinputInterface);

        // Lower libinput's log priority to DEBUG so its internal
        // rejections (device classification, quirk application, udev
        // lookups) appear on our stderr — which bmc-openwrt's service
        // wrapper tees into bmc.log.
        set_libinput_debug_priority(&libinput_context);

        // Keep a cloned handle so the retry timer can call
        // `path_add_device` after the primary handle is moved into
        // `LibinputInputBackend::new`. `Libinput` is a refcounted
        // wrapper around the same C context; devices added through
        // either handle are visible to the backend's poll loop.
        let retry_context = libinput_context.clone();
        let mut primary_context = libinput_context;
        let initial_added = register_touch_devices(&mut primary_context, input_nodes);

        let backend = LibinputInputBackend::new(primary_context);
        if let Err(e) = loop_handle.insert_source(backend, |event, (), state| {
            state.handle_input_event(event);
        }) {
            tracing::error!("Failed to register libinput backend with event loop: {e}");
        }

        // Make the retry path reachable from `DeviceRemoved` as well —
        // mid-run device loss (kernel module reload, VM hotplug) can leave
        // touch dead just as a startup race can. `None` when explicit
        // input nodes were configured, so retry is disabled.
        app_state.retry_libinput = (!has_explicit_input_nodes).then_some(retry_context);

        if initial_added == 0 {
            tracing::warn!(
                "libinput has no devices registered at startup; touch input is currently disabled. \
                 Check DeviceAccessConfig::with_input_node and the evdev node permissions."
            );
            app_state.schedule_touch_discovery_retry();
        }

        tracing::info!("Compositor event loop starting");

        #[cfg(feature = "profiling")]
        let mut loop_w = ii_stopwatch::StopWatch::default();
        #[cfg(feature = "profiling")]
        let mut render_w = ii_stopwatch::StopWatch::default();
        #[cfg(feature = "profiling")]
        let mut dispatch_w = ii_stopwatch::StopWatch::default();
        #[cfg(feature = "profiling")]
        let mut every = ii_stopwatch::Every::new(std::time::Duration::from_secs(5));

        // Main event loop — fully event-driven via calloop.
        //
        // Calloop event sources (registered above):
        //   - Wayland display fd  → client commits, protocol events
        //   - Wayland listener fd → new client connections
        //   - DRM device fd       → vblank / page-flip-complete (HW only)
        //   - Command channel     → scene changes, shutdown, settings
        //   - Callback tick timer → fire pending frame callbacks at 16 ms
        //                           cadence; in headless mode also
        //                           synthesises vblank-like state transitions
        //
        // State machine per iteration:
        //   1. Process protocol events (widget connect/disconnect/actions)
        //   2. If `needs_redraw()` (damage non-empty) — attempt render:
        //      a. `is_flip_pending()` → skip, damage stays for next wake
        //      b. render succeeds → `clear_output_damage()` clears the derived
        //         `needs_redraw()`, send layer frame callbacks
        //      c. render fails → `RenderFailed`, retried on the next wake
        //   Widget frame callbacks come from the tick, and at panel rate
        //   also from the page flip, which the tick leaves them to
        //   while a frame is coming.
        //   3. Fulfill any pending capture frames from pixel cache
        //   4. `dispatch(timeout)` — sleep until the next event:
        //      - `needs_redraw() && !flip_pending` → ZERO (render ASAP)
        //      - otherwise → None (block; DRM/Wayland events will wake us)
        loop {
            ii_stopwatch::stopwatch_start!(loop_w);

            if app_state.should_exit {
                tracing::info!("Compositor shutting down");
                break;
            }

            process_protocol_events(&mut app_state);

            // Layer-shell map/unmap and screen-edge reveal happen during the
            // previous iteration's dispatch, not on a scene command, so
            // lifecycle does not re-emit on its own. Detect the combined
            // suppression predicate flipping and re-emit so scene-swipe
            // neighbors are demoted to `Dormant` when a blocker maps or an
            // edge reveals, then restored to `Prepared` when it goes away.
            let suppressed = app_state.compositor.neighbors_suppressed();
            app_state.apply_neighbors_suppressed(suppressed, Instant::now());
            let covered = app_state.compositor.opaque_layer_covers_output();
            app_state.apply_scene_covered(covered);

            // A modal full-screen overlay (alarm, startup) mapping or unmapping
            // is not a scene command either, so — like the suppression check
            // above — detect it here and tell the settings-tray to retract
            // via `deck_settings_v1.preempted`. Generic: any full-screen
            // preempting overlay drives this, so new modal overlays need no
            // wiring and the tray binds no overlay-specific protocol.
            let modal_overlays = app_state.compositor.modal_overlays();
            if let Some(preemption) = crate::compositor::layer_surface::preemption_change(
                &app_state.last_modal_overlays,
                &modal_overlays,
            ) {
                app_state.compositor.settings.set_preempted(preemption);
            }
            app_state.last_modal_overlays = modal_overlays;

            app_state.refresh_redraw_state();

            // Whether the committed scene's frame was handled this iteration —
            // rendered on the GPU, or damage-processed in headless mode. Gates
            // the deferred lifecycle flush below so transitions go out only
            // after the frame is handled.
            let mut frame_handled = false;

            if let Some(renderer) = &mut app_state.scene_renderer {
                // Invalidate texture cache for destroyed buffers — do this
                // unconditionally so GPU resources are freed promptly even
                // when the compositor is idle.
                if !app_state.compositor.invalidated_buffers.is_empty() {
                    let invalidated: Vec<_> =
                        std::mem::take(&mut app_state.compositor.invalidated_buffers);
                    renderer.invalidate_textures(&invalidated);
                }

                // Bootstrap: if a capture frame request arrived before any
                // render has happened, force a render so `update_capture_cache`
                // populates the cache. Otherwise the first capture would always
                // be failed by `fulfill_from_cache` with `Unknown` (default
                // empty cache), which the relay treats as fatal.
                if !app_state.compositor.pending_capture_frames.is_empty()
                    && !renderer.capture_cache_ready()
                    && !app_state.compositor.widget_buffers.is_empty()
                {
                    app_state.redraw_state = app_state.redraw_state.queue();
                }

                // Gate rendering on flip_pending: if a prior page-flip has not
                // completed yet, skip rendering this iteration. We must avoid
                // draining `dirty_buffers` on the flip-pending path — otherwise
                // the dirty-set for DMA-BUFs committed during the flip is lost
                // and `import_textures` never reimports them, causing permanent
                // "No cached texture" spam until the next client commit.
                // The DRM fd wake will re-enter this block once the flip lands.
                let should_render = matches!(app_state.redraw_state, RedrawState::Queued)
                    && !renderer.output().is_flip_pending();

                if should_render {
                    ii_stopwatch::stopwatch_start!(render_w);
                    let dirty: Vec<_> = std::mem::take(&mut app_state.compositor.dirty_buffers);
                    let capture_frames: Vec<_> =
                        std::mem::take(&mut app_state.compositor.pending_capture_frames);
                    let capture_active = !app_state.compositor.capture_sessions.is_empty();
                    let frame_time = Instant::now();
                    let transition_frame = app_state.automatic_cycling.transition_frame(frame_time);
                    let layer_items = app_state.compositor.layer_render_items();
                    let scene_hidden = app_state.compositor.opaque_layer_covers_output();
                    let (rendered, unconsumed_captures, capture_failed) = renderer
                        .render_scene(
                            scene_hidden,
                            &app_state.compositor.widgets,
                            transition_frame,
                            frame_time,
                            &app_state.compositor.widget_buffers,
                            &layer_items,
                            &dirty,
                            capture_frames,
                            capture_active,
                            app_state.compositor.output_damage(),
                        )
                        .unwrap_or_else(|e| {
                            tracing::error!("Render error: {}", e);
                            (false, Vec::new(), false)
                        });
                    if capture_failed {
                        tracing::warn!(
                            "Disabling Wayland image-copy capture after fatal readback failure"
                        );
                        app_state.compositor.disable_capture();
                    }
                    // Return unconsumed captures (flip was pending) for the fallback path
                    app_state
                        .compositor
                        .pending_capture_frames
                        .extend(unconsumed_captures);
                    ii_stopwatch::stopwatch_stop!(render_w);

                    if rendered {
                        frame_handled = true;
                        // A layer commit marks output damage, so a queued
                        // callback always has a render coming; firing it
                        // here means "this render sampled and submitted the
                        // surface's buffer", matching core-protocol
                        // `wl_surface.frame` semantics instead of an
                        // unrelated timer tick.
                        let time = frame_callback_time_ms(renderer.output().last_vblank_ms());
                        app_state.compositor.send_layer_frame_callbacks(time);
                        app_state.compositor.clear_output_damage();
                        app_state.compositor.mark_widgets_rendered();
                    } else {
                        // import_textures runs before any bubbled render error
                        // today, so the cache is up to date even when we land
                        // here. Restore the drained IDs anyway so the invariant
                        // survives a future refactor that moves the import or
                        // introduces an earlier `?` — a stale texture cache
                        // manifests as silent rendering glitches that are a
                        // pain to bisect.
                        app_state.compositor.dirty_buffers.extend(dirty);
                    }
                    app_state.redraw_state = RedrawState::after_render(rendered);
                }

                // Fulfill pending capture frames from the pixel cache (no re-render).
                // The cache is updated by the inline capture during each render pass.
                if !app_state.compositor.pending_capture_frames.is_empty()
                    && renderer.capture_cache_ready()
                {
                    let frames: Vec<_> =
                        std::mem::take(&mut app_state.compositor.pending_capture_frames);
                    renderer.fulfill_from_cache(frames);
                }
            } else {
                // Headless: no GPU pipeline, so handling damage means dropping
                // the pending buffers/captures and parking at Idle. The damage
                // clear is load-bearing: `needs_redraw()` is derived from
                // `output_damage`, and without clearing it `refresh_redraw_state`
                // re-queues every iteration and `dispatch_timeout(Queued)` keeps
                // returning `Duration::ZERO`, spinning the loop until the 16 ms
                // tick fires.
                app_state.compositor.invalidated_buffers.clear();
                app_state.compositor.dirty_buffers.clear();
                app_state.compositor.pending_capture_frames.clear();
                app_state.compositor.clear_output_damage();
                app_state.redraw_state = RedrawState::Idle;
                // No GPU handoff to wait for; the damage clear is the headless
                // equivalent of handling the committed scene's frame, so
                // layer callbacks fire here too — otherwise they would
                // starve with no render path to drain them.
                app_state
                    .compositor
                    .send_layer_frame_callbacks(frame_callback_time_ms(None));
                frame_handled = true;
            }

            // Flush lifecycle transitions armed by a scene change — but only
            // after a render this iteration, so the host starts re-rendering
            // once the compositor's frame for the committed scene is done.
            if frame_handled {
                emit_pending_lifecycle(&mut app_state);
            }

            let _ = app_state.display.flush_clients();

            // Dispatch timeout: sleep until the next event unless we can render right now.
            //
            // `RedrawState` already encodes whether a flip is pending, and
            // `dispatch_timeout` returns `Some(ZERO)` only for `Queued` — never
            // while waiting for vblank. Polling with ZERO during a flip busy-spins
            // at ~1600 Hz and costs a full core.
            let timeout = dispatch_timeout(app_state.redraw_state);
            ii_stopwatch::stopwatch_start!(dispatch_w);
            if event_loop.dispatch(timeout, &mut app_state).is_err() {
                tracing::error!("Event loop dispatch error");
                break;
            }
            ii_stopwatch::stopwatch_stop!(dispatch_w);

            ii_stopwatch::stopwatch_stop!(loop_w);

            #[cfg(feature = "profiling")]
            if ii_stopwatch::every_expired!(every) {
                tracing::info!(
                    "compositor: loop={} render={} dispatch={}",
                    loop_w,
                    render_w,
                    dispatch_w
                );
                ii_stopwatch::stopwatch_reset!(loop_w);
                ii_stopwatch::stopwatch_reset!(render_w);
                ii_stopwatch::stopwatch_reset!(dispatch_w);
            }
        }

        // Stop clients before `app_state` drops the Wayland display they use.
        drop(startup_commands);
        tracing::info!("Compositor thread exiting");
    }
}

/// The page flip as the callback tick sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlipState {
    /// Headless: nothing renders, so damage is never cleared and must not count as a frame coming.
    NoOutput,
    Pending,
    Landed,
}

/// At panel rate, whether a flip is coming that will send the widgets their callbacks.
fn frame_in_flight(
    pacing: FramePacing,
    redraw_state: RedrawState,
    flip: FlipState,
    damage_pending: bool,
) -> bool {
    pacing == FramePacing::Panel
        && match flip {
            FlipState::NoOutput => false,
            FlipState::Pending | FlipState::Landed => {
                redraw_state.frame_coming(flip == FlipState::Pending, damage_pending)
            }
        }
}

/// Who the primary touch sequence goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TouchOwner {
    /// The surface under the finger, through `wl_touch`; after a landing only an overlay qualifies.
    Surface(Landing, Holder),
    /// No surface: none under the finger, or a widget the landed motion may have carried there.
    Nobody(Landing),
    /// The scene strip, following the finger until the lift.
    SceneStrip,
    /// The screen edge the touch revealed, until the lift.
    ScreenEdge,
}

impl Default for TouchOwner {
    fn default() -> Self {
        Self::Nobody(Landing::Plain)
    }
}

/// Whether the touch-down landed moving scenes, which rules out an edge reveal for the sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    Plain,
    LandedMotion,
}

/// What kind of surface a touch reaches: an overlay hands its touch to a newer finger, a widget never does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    Overlay,
    Widget,
}

impl TouchOwner {
    fn may_reveal_edge(self) -> bool {
        matches!(
            self,
            Self::Surface(Landing::Plain, _) | Self::Nobody(Landing::Plain)
        )
    }

    fn held_by_overlay(self) -> bool {
        matches!(self, Self::Surface(_, Holder::Overlay))
    }

    fn reaches_surface(self) -> bool {
        matches!(self, Self::Surface(..))
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "discrete latches on independent subsystems (touch sequence, redraw, retry); a state-machine refactor would tangle unrelated lifecycles"
)]
struct AppState {
    display: Display<CompositorState>,
    compositor: CompositorState,
    scene_renderer: Option<SceneRenderer>,
    listening_socket: ListeningSocket,
    action_tx: mpsc::UnboundedSender<WidgetAction>,
    event_tx: broadcast::Sender<CompositorEvent>,
    settings_tx: mpsc::UnboundedSender<SettingsCommand>,
    alarm_tx: mpsc::UnboundedSender<AlarmCommand>,
    alarm_management_tx: mpsc::UnboundedSender<AlarmManagementCommand>,
    scene_management_tx: mpsc::UnboundedSender<SceneManagementCommand>,
    wifi_setup_tx: mpsc::UnboundedSender<WifiSetupCommand>,
    device_info_tx: mpsc::UnboundedSender<DeviceInfoCommand>,
    status_rx: mpsc::UnboundedReceiver<LedRequestStatusEvent>,
    /// Latest active scene, published to consumers via a `watch` channel.
    active_scene_tx: watch::Sender<Option<ActiveScene>>,
    /// Connected-widget set, published to consumers via a `watch` channel.
    connected_widgets_tx: watch::Sender<BTreeSet<InstanceId>>,
    /// Mirror of the set last published on `connected_widgets_tx`, updated
    /// as widgets connect and disconnect.
    connected_widgets: BTreeSet<InstanceId>,
    /// Backend-agnostic gesture state machine, driven by libinput events.
    gesture: GestureState,
    /// Touch slot that owns compositor-level scene arbitration for the
    /// current sequence. Only the first contact in an otherwise idle
    /// sequence can turn into a scene swipe.
    gesture_slot: Option<TouchSlot>,
    /// All currently active libinput touch slots.
    active_touch_slots: HashSet<TouchSlot>,
    /// Whether the last touch sequence edge reported was its start.
    touch_sequence_reported: bool,
    /// Panel visibility, read from the backlight driver on demand.
    /// While the panel is dark the primary touch-down is consumed:
    /// its `TouchSequenceStarted` wakes the screen,
    /// but the touch must not reach gesture arbitration or `wl_touch` delivery.
    ///
    /// Deliberately not a `bool` mirrored from a screen-power command to keep
    /// the backlight driver a single source of the truth.
    screen_visibility: Option<Arc<dyn ScreenVisibility>>,
    /// Who the current primary touch sequence goes to; reset at its end.
    /// Kept apart from `gesture.drag_active()` so the cancel on the first drag sample
    /// and the end of the drag on release stay unambiguous
    /// even when the gesture state machine resets `drag_active` mid-handler.
    touch_owner: TouchOwner,
    /// `true` when at least one `wl_touch` event has been emitted since
    /// the last `wl_touch.frame`. Ensures `wl_touch.frame` is sent exactly
    /// once per libinput `TouchFrame` that produced forwarding.
    touch_frame_dirty: bool,
    /// Where the widget last saw the primary touch, while it still owns it.
    widget_touch_position: Option<smithay::input::touch::MotionEvent>,
    /// Logical (landscape) width used as the libinput coordinate range; the
    /// GT911 reports its axes already in this orientation.
    logical_width: u32,
    /// Logical (landscape) height used as the libinput coordinate range; the
    /// GT911 reports its axes already in this orientation.
    logical_height: u32,
    /// Residual per-panel rotation applied to libinput samples to produce
    /// logical-screen coordinates; the identity when the touch axes already
    /// match the logical orientation.
    touch_transform: TouchTransform,
    should_exit: bool,
    redraw_state: RedrawState,
    frame_pacing: FramePacing,
    /// Set by `after_scene_change` when a scene mutation needs its lifecycle
    /// transitions sent to widgets. The emission is deferred until the
    /// compositor has rendered one frame of the committed scene, so the host
    /// only starts re-rendering after the compositor's GPU work for that frame
    /// is done — avoiding a host/compositor render overlap across the handoff.
    pending_lifecycle_emission: bool,
    automatic_cycling: AutomaticCycling,
    pending_transition_warm_up: Option<TransitionWarmUp>,
    /// When the drag destinations were last left without buffers, bounding how
    /// long a drag can be refused while one has nothing to show.
    ///
    /// A scene arriving from dormancy allocates its export buffers fresh and
    /// re-rasterises whatever it had cached, and that work lands on the frame
    /// it becomes visible, competing with the slide for the GPU. Swiping again
    /// before it finishes queues another one behind it, which reads as a
    /// freeze. So [`AppState::scene_settled`] refuses the drag
    /// until the destination holds a buffer.
    ///
    /// Two events empty the destinations, and the clock follows both:
    /// a committed scene change, and the end of neighbour suppression.
    /// A full-screen blocker or an edge reveal demotes the neighbours
    /// to `Dormant`, releasing their buffers with no scene change in sight.
    /// Timing from the scene change alone leaves the ceiling long expired
    /// by the time they come back, admitting the next swipe onto an empty
    /// destination.
    ///
    /// A widget that never commits must stay reachable, and the renderer
    /// already has an answer for a scene with no buffers — `ScenePlaceholder` —
    /// so past the ceiling the swipe goes through and shows that rather than
    /// locking the direction for good.
    destinations_emptied_at: Option<Instant>,
    scene_cycling_timer_generation: u64,
    /// Generation guard for the swipe settle tick; a new settle invalidates an earlier one's tick.
    settle_tick_generation: u64,
    /// Generation guard for the alarm no-overlay fallback watchdog timer; a
    /// bump invalidates any in-flight timer (mirrors `scene_cycling_timer_generation`).
    alarm_fallback_generation: u64,
    /// When the ringing alarm was first observed with no live overlay; `None`
    /// while an overlay is present. Drives the `ALARM_FALLBACK_GRACE` deadline.
    alarm_no_overlay_since: Option<Instant>,
    /// Calloop handle, used to (re-)arm the touch-discovery retry timer
    /// from `schedule_touch_discovery_retry`.
    loop_handle: LoopHandle<'static, AppState>,
    /// Cloned libinput handle for `path_add_device` calls from the retry
    /// timer. `None` either before libinput is initialised or when
    /// `DeviceAccessConfig` pinned the input nodes — in pinned mode the
    /// caller chose specific paths and discovery (which the retry runs)
    /// cannot help.
    retry_libinput: Option<libinput::Libinput>,
    /// `true` while a touch-discovery retry timer is scheduled. Prevents
    /// stacking duplicate timers if multiple `DeviceRemoved` events fire
    /// in quick succession.
    touch_retry_pending: bool,
    /// Last observed value of [`CompositorState::neighbors_suppressed`]. A layer
    /// map/unmap or screen-edge reveal happens during dispatch, not on a scene
    /// command, so lifecycle would not re-emit on its own. Comparing against
    /// this each loop iteration lets us re-emit when the predicate flips,
    /// demoting scene-swipe neighbors to `Dormant` when an overlay maps or a
    /// screen edge reveals, and restoring them when it goes away.
    last_neighbors_suppressed: bool,
    /// Last observed value of [`CompositorState::opaque_layer_covers_output`], which flips
    /// on a layer commit rather than a scene command, as `last_neighbors_suppressed` does.
    last_scene_covered: bool,
    /// Last observed value of [`CompositorState::modal_overlays`]. A modal
    /// full-screen overlay maps/unmaps during dispatch, not on a scene command,
    /// so — like `last_neighbors_suppressed` — comparing against this each loop
    /// iteration lets the settings-tray retract whenever a modal overlay maps,
    /// also over another one, and be told when the last one clears.
    last_modal_overlays: Vec<ObjectId>,
}

impl AppState {
    /// Keep outgoing widgets animated during warm-up.
    /// Suppress callbacks during scene motion to avoid contention with compositor work.
    /// Suppressed callbacks remain queued.
    fn widget_frame_callbacks_suppressed(&self) -> bool {
        self.compositor.widgets.strip_moving()
            || matches!(
                self.automatic_cycling.phase(),
                AutomaticCyclingPhase::Transition { .. }
            )
    }

    fn on_callback_tick(&mut self) {
        let flip = match &self.scene_renderer {
            None => FlipState::NoOutput,
            Some(renderer) if renderer.output().is_flip_pending() => FlipState::Pending,
            Some(_) => FlipState::Landed,
        };
        self.send_widget_frame_callbacks_unless_in_flight(flip);
    }

    fn send_widget_frame_callbacks_unless_in_flight(&mut self, flip: FlipState) {
        if !frame_in_flight(
            self.frame_pacing,
            self.redraw_state,
            flip,
            self.compositor.needs_redraw(),
        ) {
            self.send_widget_frame_callbacks(CallbacksUpTo::LatestCommit);
        }
    }

    fn send_widget_frame_callbacks(&mut self, up_to: CallbacksUpTo) {
        if self.widget_frame_callbacks_suppressed() {
            return;
        }
        let time = frame_callback_time_ms(
            self.scene_renderer
                .as_ref()
                .and_then(|r| r.output().last_vblank_ms()),
        );
        self.compositor.send_frame_callbacks_for_presented_widgets(
            time,
            callback_min_interval(self.frame_pacing),
            up_to,
        );
    }

    /// A transition draws its next frame as soon as the last one is on the panel,
    /// rather than waiting for the cycling tick, which drifts against vblank.
    /// At panel rate the flip also sends the widgets their frame callbacks.
    fn on_page_flip(&mut self) {
        self.redraw_if_in_transition();
        if self.frame_pacing == FramePacing::Panel {
            self.send_widget_frame_callbacks(CallbacksUpTo::LastRender);
        }
    }

    fn redraw_if_in_transition(&mut self) {
        if matches!(
            self.automatic_cycling.phase(),
            AutomaticCyclingPhase::Transition { .. }
        ) {
            self.compositor.mark_output_damage();
        }
    }

    fn active_scene_cycle_duration(&self) -> Duration {
        self.compositor
            .widgets
            .active_scene()
            .cycle_duration
            .unwrap_or(self.automatic_cycling.default_duration())
    }

    fn reevaluate_automatic_cycling(&mut self, now: Instant) {
        let transition_was_active = matches!(
            self.automatic_cycling.phase(),
            AutomaticCyclingPhase::PreTransition { .. } | AutomaticCyclingPhase::Transition { .. }
        );
        let touch_active = !self.active_touch_slots.is_empty();
        if touch_active {
            self.cancel_automatic_transition_for_interruption();
        }
        self.automatic_cycling.reevaluate(
            now,
            self.compositor.widgets.can_drag(),
            self.compositor.widgets.scene_count(),
            touch_active,
        );
        if transition_was_active
            && !matches!(
                self.automatic_cycling.phase(),
                AutomaticCyclingPhase::PreTransition { .. }
                    | AutomaticCyclingPhase::Transition { .. }
            )
        {
            if self.compositor.widgets.automatic_transition_active() {
                self.cancel_automatic_transition_for_interruption();
            } else {
                self.finish_automatic_transition_interruption();
            }
        }
        self.schedule_scene_cycling_timer(now);
    }

    /// Re-emit lifecycle when the neighbour-suppression predicate flips,
    /// and restart the drag ceiling when it clears.
    ///
    /// Suppression releases the neighbours' buffers without a scene change.
    /// The moment it ends they are `Prepared` again and owe a buffer each.
    /// [`Self::scene_settled`] measures the wait from here; timed from the last
    /// scene change instead, a long-settled scene leaves the ceiling already
    /// expired and the next drag lands on an empty destination.
    fn apply_neighbors_suppressed(&mut self, suppressed: bool, now: Instant) {
        if suppressed == self.last_neighbors_suppressed {
            return;
        }
        self.last_neighbors_suppressed = suppressed;
        emit_lifecycle_transitions(self);
        if !suppressed {
            self.destinations_emptied_at = Some(now);
        }
    }

    /// Re-emit lifecycle when an opaque layer starts or stops covering the output,
    /// parking the visible widgets in `Prepared` or bringing them back.
    ///
    /// Cycling pauses while covered, so no hidden scene warms up or slides in,
    /// and the scene left under the layer is the one it uncovers.
    ///
    /// An armed deferred emission is left to carry it,
    /// as it reads the states when it flushes.
    fn apply_scene_covered(&mut self, covered: bool) {
        if covered == self.last_scene_covered {
            return;
        }
        self.last_scene_covered = covered;
        self.automatic_cycling.set_covered(covered);
        self.reevaluate_automatic_cycling(Instant::now());
        if !self.pending_lifecycle_emission {
            emit_lifecycle_transitions(self);
        }
    }

    /// Whether the scene this drag is heading for has content to show.
    ///
    /// Asked of the destination alone, so a drag back toward a scene that is
    /// ready is never refused because the *other* neighbour is not. Answered
    /// from the buffers each widget currently holds: they are dropped per
    /// instance on sleep and reappear on the first commit after waking, so no
    /// snapshot has to be armed at the scene change and no generation compared.
    fn scene_settled(&mut self, now: Instant) -> bool {
        let Some(drag) = self.gesture.drag_info() else {
            return true;
        };
        let direction = Direction::revealed_at(drag.offset_px());
        let Some(destination) = self.compositor.widgets.neighbor_scene(direction) else {
            return true;
        };
        let buffers = &self.compositor.widget_buffers;
        if scene_buffers_committed(destination, |id| buffers.iter().any(|(_, held)| held == id)) {
            return true;
        }
        if self
            .destinations_emptied_at
            .is_none_or(|at| now.saturating_duration_since(at) >= TRANSITION_WARM_UP_TIMEOUT)
        {
            return true;
        }
        tracing::debug!(
            ?direction,
            "scene drag refused: destination has no buffers yet"
        );
        false
    }

    fn reset_automatic_waiting(&mut self, now: Instant) {
        self.cancel_automatic_transition_for_interruption();
        self.automatic_cycling.reset_waiting(
            now,
            self.compositor.widgets.scene_count(),
            !self.active_touch_slots.is_empty(),
        );
        self.schedule_scene_cycling_timer(now);
    }

    fn pause_automatic_cycling_for_touch(&mut self, now: Instant) {
        self.cancel_automatic_transition_for_interruption();
        self.automatic_cycling.reevaluate(
            now,
            self.compositor.widgets.can_drag(),
            self.compositor.widgets.scene_count(),
            true,
        );
        self.schedule_scene_cycling_timer(now);
    }

    /// Pause automatic cycling for a touch, first finishing at its target a transition already moving on screen,
    /// as reverting it would snap the outgoing scene back mid-way. Returns whether one was moving.
    fn land_automatic_transition_for_touch(&mut self, now: Instant) -> bool {
        let moving = matches!(
            self.automatic_cycling.phase(),
            AutomaticCyclingPhase::Transition { .. }
        );
        if moving {
            self.commit_automatic_transition(now);
        }
        self.pause_automatic_cycling_for_touch(now);
        moving
    }

    fn cancel_automatic_transition_for_interruption(&mut self) {
        if !self.compositor.widgets.automatic_transition_active() {
            return;
        }

        self.compositor.widgets.cancel_automatic_transition();
        self.finish_automatic_transition_interruption();
        self.compositor.mark_output_damage();
        if self.pending_lifecycle_emission {
            return;
        }

        let next = self.compositor.emitted_lifecycle_states();
        let mut lifecycle = self.compositor.lifecycle.clone();
        let emission = lifecycle.step(&next);
        if !emission.releases.is_empty() {
            self.pending_lifecycle_emission = true;
            return;
        }

        let emission = emit_lifecycle_transitions(self);
        debug_assert!(
            emission.releases.is_empty(),
            "BUG: reverting an automatic transition restores widgets to \
             Visible/Prepared and must not release dormant buffers",
        );
    }

    fn discard_automatic_transition_for_scene_replacement(&mut self) {
        self.compositor.widgets.cancel_automatic_transition();
        self.finish_automatic_transition_interruption();
    }

    fn finish_automatic_transition_interruption(&mut self) {
        self.pending_transition_warm_up = None;
    }

    fn schedule_scene_cycling_timer(&mut self, now: Instant) {
        let delay = self
            .automatic_cycling
            .next_delay(now, self.active_scene_cycle_duration());
        self.rearm_scene_cycling_timer(delay);
    }

    /// Invalidate any pending scene-cycling timer (by bumping the
    /// generation) and, when `delay` is `Some`, arm a fresh one. A `None`
    /// delay leaves cycling idle — the generation bump alone drops the old
    /// timer so a paused machine stops firing.
    fn rearm_scene_cycling_timer(&mut self, delay: Option<Duration>) {
        debug_assert_eq!(
            self.compositor.widgets.automatic_transition_active(),
            matches!(
                self.automatic_cycling.phase(),
                AutomaticCyclingPhase::PreTransition { .. }
                    | AutomaticCyclingPhase::Transition { .. }
            ),
            "BUG: tracker transition and cycling phase disagree"
        );
        self.scene_cycling_timer_generation = self.scene_cycling_timer_generation.saturating_add(1);
        let Some(delay) = delay else {
            return;
        };
        let generation = self.scene_cycling_timer_generation;
        let timer = Timer::from_duration(delay);
        let result = self.loop_handle.insert_source(timer, move |_, (), state| {
            if state.scene_cycling_timer_generation != generation {
                return TimeoutAction::Drop;
            }
            state.on_scene_cycling_timer(Instant::now());
            TimeoutAction::Drop
        });
        if let Err(e) = result {
            tracing::error!("failed to schedule scene cycling timer: {e}");
        }
    }

    /// Drive a swipe settle's frames, one output damage per [`ANIMATION_TICK`].
    fn arm_settle_tick(&mut self) {
        self.settle_tick_generation = self.settle_tick_generation.saturating_add(1);
        let generation = self.settle_tick_generation;
        let timer = Timer::from_duration(ANIMATION_TICK);
        let result = self.loop_handle.insert_source(timer, move |_, (), state| {
            if state.settle_tick_generation == generation && state.on_settle_tick(Instant::now()) {
                TimeoutAction::ToDuration(ANIMATION_TICK)
            } else {
                TimeoutAction::Drop
            }
        });
        if let Err(e) = result {
            tracing::error!("failed to schedule the swipe settle tick, landing the settle: {e}");
            // Nothing else would end it, and it holds the scene change and widget animation.
            self.land_swipe_settle(WidgetTracker::land_settle);
        }
    }

    /// One settle frame. Returns whether the settle still runs.
    fn on_settle_tick(&mut self, now: Instant) -> bool {
        if !self.compositor.widgets.settling() {
            return false;
        }
        self.compositor.mark_output_damage();
        if self.land_swipe_settle(|widgets| widgets.finish_landed_settle(now)) {
            self.reset_automatic_waiting(now);
            return false;
        }
        true
    }

    /// Land a swipe settle through `land`, then apply what the landing changed:
    /// the lifecycle, and after a commit the new active scene. Returns whether a settle landed.
    fn land_swipe_settle(
        &mut self,
        land: impl FnOnce(&mut WidgetTracker) -> Option<SettleTarget>,
    ) -> bool {
        let active_scene_before = (
            self.compositor.widgets.active_scene_id(),
            self.compositor.widgets.active_visible_widget_ids(),
        );
        let Some(target) = land(&mut self.compositor.widgets) else {
            return false;
        };
        after_scene_change(self);
        if target == SettleTarget::Commit {
            emit_active_scene_changed_if_changed(self, &active_scene_before);
        }
        true
    }

    /// Arm the no-overlay fallback watchdog for a freshly-ringing alarm. Seeds
    /// `alarm_no_overlay_since` when no overlay is bound at fire time so that
    /// case dismisses exactly `ALARM_FALLBACK_GRACE` later, then polls every
    /// `ALARM_FALLBACK_POLL` to catch a mid-ring overlay crash. Bumping the
    /// generation drops any previously-armed watchdog.
    fn arm_alarm_fallback(&mut self) {
        self.alarm_no_overlay_since =
            (!self.compositor.alarm.has_live_overlay()).then(Instant::now);
        self.alarm_fallback_generation = self.alarm_fallback_generation.saturating_add(1);
        let generation = self.alarm_fallback_generation;
        let timer = Timer::from_duration(ALARM_FALLBACK_POLL);
        let result = self.loop_handle.insert_source(timer, move |_, (), state| {
            if generation != state.alarm_fallback_generation || !state.compositor.alarm.is_ringing()
            {
                return TimeoutAction::Drop;
            }
            if state.on_alarm_fallback_tick(Instant::now()) {
                TimeoutAction::ToDuration(ALARM_FALLBACK_POLL)
            } else {
                TimeoutAction::Drop
            }
        });
        if let Err(e) = result {
            tracing::error!("failed to schedule alarm fallback timer: {e}");
        }
    }

    /// Invalidate the fallback watchdog (alarm stopped / dismissed elsewhere).
    fn cancel_alarm_fallback(&mut self) {
        self.alarm_fallback_generation = self.alarm_fallback_generation.saturating_add(1);
        self.alarm_no_overlay_since = None;
    }

    /// One watchdog poll. Returns whether to keep polling. With a live overlay,
    /// the overlay owns the alarm — reset the no-overlay clock and keep watching
    /// in case it later crashes. With no overlay for `ALARM_FALLBACK_GRACE`,
    /// auto-dismiss and stop polling (bmc's `stop` follows and clears `ringing`).
    fn on_alarm_fallback_tick(&mut self, now: Instant) -> bool {
        if self.compositor.alarm.has_live_overlay() {
            self.alarm_no_overlay_since = None;
            return true;
        }
        let since = *self.alarm_no_overlay_since.get_or_insert(now);
        if now.duration_since(since) < ALARM_FALLBACK_GRACE {
            return true;
        }
        tracing::warn!("alarm ringing with no live overlay; auto-dismissing");
        self.compositor.alarm.request_dismiss();
        self.alarm_no_overlay_since = None;
        false
    }

    fn on_scene_cycling_timer(&mut self, now: Instant) {
        let action = self
            .automatic_cycling
            .on_timer(now, self.active_scene_cycle_duration());
        match action {
            AutomaticCyclingAction::None => {
                self.redraw_if_in_transition();
                self.schedule_scene_cycling_timer(now);
            }
            AutomaticCyclingAction::BeginPreTransition => {
                if let Some(target) = self.compositor.widgets.begin_automatic_transition_to_next() {
                    self.automatic_cycling.enter_pre_transition(now);
                    let emission = emit_lifecycle_transitions(self);
                    debug_assert!(
                        emission.releases.is_empty(),
                        "automatic pre-transition must not release dormant buffers before slide"
                    );
                    self.pending_transition_warm_up =
                        emit_transition_incoming_for_target(self, target, now);
                    self.schedule_scene_cycling_timer(now);
                } else {
                    self.reset_automatic_waiting(now);
                }
            }
            AutomaticCyclingAction::BeginTransition(transition) => {
                debug_assert!(
                    matches!(
                        self.automatic_cycling.phase(),
                        AutomaticCyclingPhase::PreTransition { .. }
                    ),
                    "BUG: BeginTransition is only produced by the PreTransition phase",
                );
                if !self.take_transition_warm_up(now) {
                    return;
                }
                self.automatic_cycling.enter_transition(
                    now,
                    transition,
                    self.compositor.widgets.screen_width(),
                );
                self.compositor.mark_output_damage();
                self.schedule_scene_cycling_timer(now);
            }
            AutomaticCyclingAction::FinishTransition => {
                // A zero-length (None) transition finishes straight from
                // PreTransition, so the warm-up gate applies here too; after
                // an animated transition the warm-up is already taken and
                // the gate passes vacuously.
                if !self.take_transition_warm_up(now) {
                    return;
                }
                self.commit_automatic_transition(now);
            }
        }
    }

    /// Take the pending transition warm-up if the incoming widgets have
    /// rendered (or the warm-up timed out); otherwise rearm the cycling
    /// timer for a retry and return `false`.
    fn take_transition_warm_up(&mut self, now: Instant) -> bool {
        if !transition_warm_up_ready(
            self.pending_transition_warm_up.as_ref(),
            now,
            |instance_id| self.compositor.latest_widget_generation(instance_id),
        ) {
            tracing::debug!("scene cycling transition waiting for warm-up render");
            self.rearm_scene_cycling_timer(Some(TRANSITION_WARM_UP_RETRY));
            return false;
        }
        self.pending_transition_warm_up = None;
        true
    }

    /// Commit the in-flight automatic transition: the target scene becomes
    /// current, and the cycler returns to waiting for the next period.
    fn commit_automatic_transition(&mut self, now: Instant) {
        let active_scene_before = (
            self.compositor.widgets.active_scene_id(),
            self.compositor.widgets.active_visible_widget_ids(),
        );
        self.pending_transition_warm_up = None;
        self.compositor.widgets.finish_automatic_transition();
        after_scene_change(self);
        emit_active_scene_changed_if_changed(self, &active_scene_before);
        self.reset_automatic_waiting(now);
    }

    /// Schedule (or skip) a touch-discovery retry ladder.
    ///
    /// Idempotent: returns early when discovery is disabled (`with_input_node`
    /// override pinned the paths) or a retry is already scheduled. The timer
    /// fires on calloop's main poll loop, walks sysfs, and adds any newly
    /// discovered touch nodes via `path_add_device`. Self-terminates after
    /// success or budget exhaustion (5 attempts, ~6.25 s total).
    fn schedule_touch_discovery_retry(&mut self) {
        if self.touch_retry_pending {
            return;
        }
        // `None` here means retry is disabled — either libinput hasn't been
        // initialised yet, or the caller pinned explicit input nodes (in
        // which case `discover_touch_node` has nothing to add).
        let Some(mut retry_context) = self.retry_libinput.clone() else {
            return;
        };
        let mut attempt = 0_usize;
        let timer = Timer::from_duration(TOUCH_DISCOVERY_BACKOFFS[0]);
        let result = self.loop_handle.insert_source(timer, move |_, (), state| {
            attempt += 1;
            let nodes: Vec<PathBuf> = discover_touch_node().into_iter().collect();
            let added = if nodes.is_empty() {
                tracing::debug!("Touch discovery retry {attempt}: no candidate nodes in sysfs");
                0
            } else {
                register_touch_devices(&mut retry_context, &nodes)
            };
            if added > 0 {
                state.touch_retry_pending = false;
                tracing::info!(
                    "Touch input recovered on discovery retry {attempt} ({added} device(s))"
                );
                return TimeoutAction::Drop;
            }
            if attempt >= TOUCH_DISCOVERY_BACKOFFS.len() {
                state.touch_retry_pending = false;
                tracing::error!(
                    "Touch discovery retry budget exhausted after {attempt} attempts; \
                         touch input remains disabled until restart"
                );
                return TimeoutAction::Drop;
            }
            let next = TOUCH_DISCOVERY_BACKOFFS[attempt];
            tracing::debug!(
                "Touch discovery retry {attempt} produced no devices; retrying in {next:?}"
            );
            TimeoutAction::ToDuration(next)
        });
        match result {
            Ok(_) => self.touch_retry_pending = true,
            Err(e) => tracing::error!("Failed to schedule touch discovery retry timer: {e}"),
        }
    }

    fn refresh_redraw_state(&mut self) {
        let flip_pending = self
            .scene_renderer
            .as_ref()
            .is_some_and(|r| r.output().is_flip_pending());
        self.redraw_state = self.redraw_state.on_vblank(flip_pending);

        if self.compositor.needs_redraw() {
            self.redraw_state = self.redraw_state.queue();
        }
    }

    fn handle_input_event<B: InputBackend>(&mut self, event: InputEvent<B>) {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "keyboard/pointer/gesture/tablet events are not used by this product"
        )]
        match event {
            InputEvent::DeviceAdded { device } => {
                tracing::info!("libinput device added: {}", device.name());
            }
            InputEvent::DeviceRemoved { device } => {
                tracing::info!("libinput device removed: {}", device.name());
                // The removed device may be the touch source. If a sequence
                // was in flight, cancel it so `active_touch_slots` and the
                // gesture state machine don't lock out future touches.
                if !self.active_touch_slots.is_empty() {
                    self.on_touch_cancel();
                }
                // Re-arm discovery in case the touch device went away. The
                // retry helper is a no-op when discovery is disabled (explicit
                // nodes) or already pending; if a touch device is still alive,
                // `path_add_device` is idempotent and the timer drops itself.
                self.schedule_touch_discovery_retry();
            }
            InputEvent::TouchDown { event } => {
                #[cfg(feature = "profiling")]
                self.record_touch_time(smithay::backend::input::Event::time(&event));
                self.on_touch_down(&event);
            }
            InputEvent::TouchMotion { event } => {
                #[cfg(feature = "profiling")]
                self.record_touch_time(smithay::backend::input::Event::time(&event));
                self.on_touch_motion(&event);
            }
            InputEvent::TouchUp { event } => self.on_touch_up(&event),
            InputEvent::TouchCancel { .. } => self.on_touch_cancel(),
            InputEvent::TouchFrame { .. } => self.on_touch_frame(),
            _ => {}
        }
        self.report_touch_sequence_change();
    }

    #[cfg(feature = "profiling")]
    fn record_touch_time(&mut self, micros: u64) {
        if let Some(renderer) = &mut self.scene_renderer {
            renderer.output_mut().touched(Duration::from_micros(micros));
        }
    }

    /// Tell bmc when the panel goes from untouched to touched or back.
    ///
    /// Judged once per input event rather than wherever `active_touch_slots` changes,
    /// so no path that adds or clears a slot can forget to report.
    fn report_touch_sequence_change(&mut self) {
        let active = !self.active_touch_slots.is_empty();
        if active == self.touch_sequence_reported {
            return;
        }
        self.touch_sequence_reported = active;
        let edge = if active {
            CompositorEvent::TouchSequenceStarted
        } else {
            CompositorEvent::TouchSequenceEnded
        };
        let _ = self.event_tx.send(edge);
    }

    /// Map a libinput absolute touch event into logical-screen space.
    ///
    /// The GT911 reports its `ABS_X` / `ABS_Y` axes already aligned with the
    /// logical landscape orientation the widget tree paints into, so the
    /// sample is scaled directly against the logical dimensions. The profile's
    /// `touch_transform` then applies any residual per-panel rotation.
    fn touch_location<B: InputBackend>(
        &self,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        #[expect(
            clippy::cast_possible_wrap,
            reason = "logical dimensions are panel-sized and fit in i32"
        )]
        let lw = self.logical_width as i32;
        #[expect(
            clippy::cast_possible_wrap,
            reason = "logical dimensions are panel-sized and fit in i32"
        )]
        let lh = self.logical_height as i32;
        let raw_x = event.x_transformed(lw);
        let raw_y = event.y_transformed(lh);
        let (lx, ly) = touch_to_logical(
            raw_x,
            raw_y,
            f64::from(self.logical_width),
            f64::from(self.logical_height),
            self.touch_transform,
        );
        Point::<f64, Logical>::from((lx, ly))
    }

    fn on_touch_down<B: InputBackend>(
        &mut self,
        event: &(impl AbsolutePositionEvent<B> + TouchEventTrait<B>),
    ) {
        use smithay::input::touch::{DownEvent, MotionEvent};
        use smithay::utils::SERIAL_COUNTER;

        // No-overlay fallback: while an alarm rings with no overlay to show its
        // Stop/Snooze buttons, any touch dismisses it immediately. Consume the
        // touch so it does not also drive gestures/scene drags on the widget
        // behind. With a live overlay this is skipped — the overlay owns input.
        if self.compositor.alarm.is_ringing() && !self.compositor.alarm.has_live_overlay() {
            tracing::info!("touch dismissed alarm ringing with no live overlay");
            self.compositor.alarm.request_dismiss();
            return;
        }

        let location = self.touch_location(event);
        let time = event.time_msec();
        let slot = event.slot();

        let sequence_was_idle = self.active_touch_slots.is_empty();
        self.active_touch_slots.insert(slot);

        // Single-touch policy: only the first contact in an otherwise
        // idle sequence is forwarded to wl_touch or drives the gesture
        // state machine. The Goodix GT911 can report multiple slots,
        // but the widget set (utility gauges, dashboards) has no pinch,
        // rotate or pan gestures, and the scene-swipe arbitration only
        // drives the primary slot. Forwarding secondary slots would
        // produce wl_touch events with no matching down/cancel
        // lifecycle once the primary promotes to a scene drag. We
        // still track secondary slots in `active_touch_slots` so the
        // next sequence cannot start until every finger is lifted.
        //
        // Rework point for future multi-touch support: introduce
        // per-slot wl_touch lifecycle tracking here rather than
        // papering over the state machine downstream.
        //
        // A finger landing on a system overlay while a surface holds the primary touch takes it over:
        // fast typing on the keyboard lands the next key before the last one lifts,
        // so the old touch ends with its lift here and the new one starts as a sequence of its own.
        // The old finger's own motion and lift then miss `gesture_slot` and are dropped.
        // It starts a sequence too when no primary is left, the newer finger having lifted first.
        // A widget keeps its single touch, so a second finger never lifts the first into a tap.
        if !sequence_was_idle {
            let lands_on_overlay = self
                .compositor
                .touch_focus_at(location.x, location.y)
                .is_some_and(|(surface, _)| self.compositor.surface_has_layer_role(&surface));
            let primary_yields = self.gesture_slot.is_none() || self.touch_owner.held_by_overlay();
            if !(lands_on_overlay && primary_yields) {
                tracing::warn!(
                    ?slot,
                    primary_slot = ?self.gesture_slot,
                    active_slots = ?self.active_touch_slots,
                    "ignoring non-primary touch slot: single-touch policy"
                );
                return;
            }
            self.lift_primary(time);
        }

        // Read the panel before `handle_input_event` reports the sequence start and wakes it.
        //
        // If the backlight state cannot be read, assume that the screen
        // is on, as an unreadable backlight must not silently eat every touch.
        let screen_was_visible = self.screen_visibility.as_ref().is_none_or(|visibility| {
            visibility.is_visible().unwrap_or_else(|err| {
                tracing::warn!(error = %err, "backlight state unreadable; assuming screen is visible");
                true
            })
        });

        // A touch on a dark panel only wakes the screen.
        //
        // The user cannot see what is under the finger, so it must not
        // reach gesture arbitration or `wl_touch` delivery. Leaving
        // `gesture_slot` unset makes the single-touch-policy checks swallow
        // the sequence's motion/up too.
        if !screen_was_visible {
            self.pause_automatic_cycling_for_touch(Instant::now());
            tracing::info!("consumed touch on dark screen: wake only");
            return;
        }
        let landed_transition = self.land_automatic_transition_for_touch(Instant::now());
        // Landed rather than caught, so the next swipe starts from rest under the usual rules.
        let landed_settle = self.land_swipe_settle(WidgetTracker::land_settle);
        let landed_motion = landed_transition || landed_settle;

        self.gesture_slot = Some(slot);
        self.gesture.on_down(location, time);

        let touch_handle = self.compositor.touch_handle.clone();
        let focus = self.compositor.touch_focus_at(location.x, location.y);
        self.touch_owner = match (landed_motion, &focus) {
            (false, Some((surface, _))) => {
                let holder = if self.compositor.surface_has_layer_role(surface) {
                    Holder::Overlay
                } else {
                    Holder::Widget
                };
                TouchOwner::Surface(Landing::Plain, holder)
            }
            (false, None) => TouchOwner::Nobody(Landing::Plain),
            (true, Some((surface, _))) if self.compositor.surface_has_layer_role(surface) => {
                TouchOwner::Surface(Landing::LandedMotion, Holder::Overlay)
            }
            (true, _) => TouchOwner::Nobody(Landing::LandedMotion),
        };
        if !self.touch_owner.reaches_surface() {
            return;
        }
        touch_handle.down(
            &mut self.compositor,
            focus,
            &DownEvent {
                slot,
                time,
                location,
                serial: SERIAL_COUNTER.next_serial(),
            },
        );
        self.widget_touch_position = Some(MotionEvent {
            slot,
            time,
            location,
        });
        self.touch_frame_dirty = true;
    }

    /// Take the primary touch away from the widget that has it.
    ///
    /// smithay's `TouchInnerHandle::cancel` skips a touch point already framed (`current >= pending`),
    /// and libinput frames every batch.
    /// So the cancel follows a motion repeating where the widget last saw the touch.
    fn cancel_widget_touch(&mut self) {
        let touch_handle = self.compositor.touch_handle.clone();
        if let Some(last_seen) = self.widget_touch_position.take() {
            touch_handle.motion(&mut self.compositor, None, &last_seen);
        }
        touch_handle.cancel(&mut self.compositor);
    }

    fn on_touch_motion<B: InputBackend>(
        &mut self,
        event: &(impl AbsolutePositionEvent<B> + TouchEventTrait<B>),
    ) {
        use smithay::input::touch::MotionEvent;

        let location = self.touch_location(event);
        let time = event.time_msec();
        let slot = event.slot();

        // Single-touch policy: drop motion from non-primary slots. See
        // `on_touch_down` for the full rationale.
        if self.gesture_slot != Some(slot) {
            return;
        }

        let activation = self.gesture.on_motion(location, time);

        if self.touch_owner != TouchOwner::ScreenEdge
            && let MotionActivation::RevealEdge(gesture_border) = activation
        {
            use deck_screen_edge_v1::server::deck_screen_edge_manager_v1::Border;

            let border = match gesture_border {
                GestureBorder::Top => Border::Top,
                GestureBorder::Bottom => Border::Bottom,
            };
            if self.touch_owner.may_reveal_edge() && self.compositor.trigger_screen_edge(border) {
                tracing::info!(
                    slot = ?slot,
                    x = location.x,
                    y = location.y,
                    time_ms = time,
                    ?border,
                    "screen-edge swipe consumed"
                );
                self.gesture.confirm_edge_reveal();
                self.touch_owner = TouchOwner::ScreenEdge;
                self.cancel_widget_touch();
                return;
            }
            self.gesture.reject_edge_reveal();
            tracing::info!(
                ?border,
                touch_owner = ?self.touch_owner,
                "reveal gesture activated, but no edge consumed it"
            );
        }
        if self.touch_owner == TouchOwner::ScreenEdge {
            return;
        }

        let drag_activated = matches!(activation, MotionActivation::SceneDrag);

        if drag_activated
            && self.touch_owner != TouchOwner::SceneStrip
            && self.compositor.widgets.can_drag()
            && !self.compositor.neighbors_suppressed()
            && self.scene_settled(Instant::now())
        {
            // Mid-touch transition: arbitrate to scene drag and cancel the
            // wl_touch sequence the widget is currently seeing. Skipped when
            // the layout has only one scene — there is nothing to swipe to,
            // so the widget keeps owning the touch sequence.
            self.touch_owner = TouchOwner::SceneStrip;
            self.cancel_widget_touch();
            self.compositor.widgets.start_drag();
        }

        if self.touch_owner == TouchOwner::SceneStrip {
            if let Some(info) = self.gesture.drag_info() {
                self.compositor.widgets.update_drag(info.offset_px());
                after_drag_scene_update(self);
            }
        } else if self.touch_owner.reaches_surface() {
            let touch_handle = self.compositor.touch_handle.clone();
            let focus = self.compositor.touch_focus_at(location.x, location.y);
            let motion = MotionEvent {
                slot,
                time,
                location,
            };
            touch_handle.motion(&mut self.compositor, focus, &motion);
            self.widget_touch_position = Some(motion);
            self.touch_frame_dirty = true;
        }
    }

    fn on_touch_up<B: InputBackend>(&mut self, event: &impl TouchEventTrait<B>) {
        let time = event.time_msec();
        let slot = event.slot();
        self.active_touch_slots.remove(&slot);
        let touch_sequence_finished = self.active_touch_slots.is_empty();

        // Single-touch policy: only the primary slot produced any
        // wl_touch or gesture state on down/motion, so only the
        // primary needs finalization here. See `on_touch_down`.
        if self.gesture_slot != Some(slot) {
            if touch_sequence_finished {
                self.reset_automatic_waiting(Instant::now());
            }
            return;
        }

        if !touch_sequence_finished {
            // Legitimate for a multi-finger hold, but also the moment a
            // leaked slot (up/cancel never delivered) becomes observable.
            tracing::info!(
                remaining_slots = ?self.active_touch_slots,
                "primary touch lifted with other slots still active"
            );
        }
        self.lift_primary(time);
        if touch_sequence_finished {
            self.reset_automatic_waiting(Instant::now());
        }
    }

    /// End the primary touch at `time` as its lift does, whether or not its finger left the glass.
    fn lift_primary(&mut self, time: u32) {
        use smithay::input::touch::UpEvent;
        use smithay::utils::SERIAL_COUNTER;

        let Some(slot) = self.gesture_slot.take() else {
            return;
        };
        self.widget_touch_position = None;
        let owner = std::mem::take(&mut self.touch_owner);
        let gesture_result = self.gesture.on_up(time);

        match owner {
            TouchOwner::ScreenEdge | TouchOwner::Nobody(_) => {}
            TouchOwner::SceneStrip => match gesture_result {
                Some(TouchGesture::DragEnd { velocity_x }) => self.end_scene_drag(velocity_x),
                other => {
                    debug_assert!(
                        false,
                        "BUG: an active scene drag always lifts as DragEnd, got {other:?}"
                    );
                    self.cancel_scene_drag();
                }
            },
            TouchOwner::Surface(..) => {
                let touch_handle = self.compositor.touch_handle.clone();
                touch_handle.up(
                    &mut self.compositor,
                    &UpEvent {
                        slot,
                        time,
                        serial: SERIAL_COUNTER.next_serial(),
                    },
                );
                self.touch_frame_dirty = true;
                if matches!(gesture_result, Some(TouchGesture::Tap)) {
                    tracing::debug!("Tap detected");
                }
            }
        }
    }

    fn end_scene_drag(&mut self, velocity_x: f32) {
        let release = self.compositor.widgets.end_drag(velocity_x, Instant::now());
        tracing::info!(?release, velocity_x, "scene drag released");
        self.after_scene_drag_release(release);
    }

    fn cancel_scene_drag(&mut self) {
        let release = self.compositor.widgets.cancel_drag(Instant::now());
        self.after_scene_drag_release(release);
    }

    /// A settle keeps the drag's lifecycle until it lands; a drag that ends at rest changes it now.
    fn after_scene_drag_release(&mut self, release: Release) {
        match release {
            Release::AtRest => after_scene_change(self),
            Release::Settles(_) => self.arm_settle_tick(),
        }
    }

    fn on_touch_cancel(&mut self) {
        self.gesture.on_cancel();
        self.gesture_slot = None;
        self.active_touch_slots.clear();

        match std::mem::take(&mut self.touch_owner) {
            TouchOwner::ScreenEdge | TouchOwner::Nobody(_) => {}
            TouchOwner::SceneStrip => self.cancel_scene_drag(),
            TouchOwner::Surface(..) => self.cancel_widget_touch(),
        }
        self.reset_automatic_waiting(Instant::now());
    }

    fn on_touch_frame(&mut self) {
        if self.touch_frame_dirty {
            let touch_handle = self.compositor.touch_handle.clone();
            touch_handle.frame(&mut self.compositor);
            self.touch_frame_dirty = false;
        }
    }
}

/// Attempt to register every `node` with `ctx` via `path_add_device`.
///
/// Returns the number of devices that libinput accepted. Callers drive
/// retry scheduling off a zero return — the function itself has no
/// notion of retries or timing.
fn register_touch_devices(ctx: &mut libinput::Libinput, nodes: &[PathBuf]) -> usize {
    let mut added = 0_usize;
    for node in nodes {
        let path_str = node.to_string_lossy();
        match ctx.path_add_device(&path_str) {
            Some(device) => {
                tracing::info!(
                    "libinput registered {} (name='{}', sysname='{}')",
                    node.display(),
                    device.name(),
                    device.sysname(),
                );
                added += 1;
            }
            None => {
                tracing::error!(
                    "libinput failed to register {}; touch input from this node is disabled",
                    node.display(),
                );
            }
        }
    }
    added
}

/// Wayland-side of lifecycle emission. Abstracts `send_lifecycle`,
/// `wl_buffer.release`, and per-client `flush` so
/// [`emit_lifecycle_batches`] is testable without an `AppState` —
/// production wires it through [`AppStateLifecycleSink`], tests through
/// an in-memory recorder.
trait LifecycleSink {
    type ClientId: Clone + PartialEq;
    fn send(&mut self, instance_id: &InstanceId, state: LifecycleState) -> Option<Self::ClientId>;
    fn release_buffers(&mut self, instance_id: &InstanceId) -> Vec<Self::ClientId>;
    fn send_transition_incoming(&mut self, instance_id: &InstanceId) -> Option<Self::ClientId>;
    fn flush(&mut self, client_id: &Self::ClientId);
}

struct AppStateLifecycleSink<'a> {
    deck_widget_state: &'a mut DeckWidgetProtocolState,
    display: &'a mut Display<CompositorState>,
    widget_buffers: &'a mut Vec<(WlBuffer, InstanceId)>,
    invalidated_buffers: &'a mut Vec<ObjectId>,
}

impl LifecycleSink for AppStateLifecycleSink<'_> {
    type ClientId = ClientId;
    fn send(&mut self, instance_id: &InstanceId, state: LifecycleState) -> Option<Self::ClientId> {
        self.deck_widget_state.send_lifecycle(instance_id, state)
    }
    fn release_buffers(&mut self, instance_id: &InstanceId) -> Vec<Self::ClientId> {
        release_widget_buffers(self.widget_buffers, self.invalidated_buffers, instance_id)
    }
    fn send_transition_incoming(&mut self, instance_id: &InstanceId) -> Option<Self::ClientId> {
        self.deck_widget_state.send_transition_incoming(instance_id)
    }
    fn flush(&mut self, client_id: &Self::ClientId) {
        if let Err(e) = self.display.backend().flush(Some(client_id.clone())) {
            tracing::warn!("lifecycle: flush for {client_id:?} failed: {e}");
        }
    }
}

/// Re-derive the lifecycle state of every widget from `WidgetTracker`,
/// step the `LifecycleEmitter`, and emit the resulting batches on each
/// widget's surface in the required order: release batch and the released
/// widgets' `wl_buffer.release` first (flush), acquire batch second
/// (flush). The flushes preserve the host's pool ordering invariant on
/// scene swaps and are scoped to only the clients that actually received
/// an event.
fn emit_lifecycle_transitions(state: &mut AppState) -> Emission {
    let next = state.compositor.emitted_lifecycle_states();
    let emission = state.compositor.lifecycle.step(&next);

    if emission.is_empty() {
        return emission;
    }

    let mut sink = AppStateLifecycleSink {
        deck_widget_state: &mut state.compositor.deck_widget_state,
        display: &mut state.display,
        widget_buffers: &mut state.compositor.widget_buffers,
        invalidated_buffers: &mut state.compositor.invalidated_buffers,
    };
    emit_lifecycle_batches(&emission, &mut sink);
    emission
}

/// Pure ordering logic, split from [`emit_lifecycle_transitions`] so
/// tests can drive it with an in-memory sink. Sends the release batch
/// and the released widgets' `wl_buffer.release`, flushes, then sends
/// the acquire batch, flushes. The flush boundary between batches is
/// the contract the protocol XML documents: a host must see the buffer
/// release before any acquire lifecycle, so an acquiring slot cannot
/// allocate while a dormant slot's buffer is still held.
fn emit_lifecycle_batches<S: LifecycleSink>(emission: &Emission, sink: &mut S) {
    let mut release_clients = send_lifecycle_batch(sink, &emission.releases, "release");
    for (instance_id, _) in &emission.releases {
        for client_id in sink.release_buffers(instance_id) {
            if !release_clients.contains(&client_id) {
                release_clients.push(client_id);
            }
        }
    }
    flush_lifecycle_clients(sink, &release_clients);
    let acquire_clients = send_lifecycle_batch(sink, &emission.acquires, "acquire");
    flush_lifecycle_clients(sink, &acquire_clients);
}

fn send_lifecycle_batch<S: LifecycleSink>(
    sink: &mut S,
    batch: &[(InstanceId, LifecycleState)],
    label: &str,
) -> Vec<S::ClientId> {
    let mut clients: Vec<S::ClientId> = Vec::new();
    for (instance_id, lifecycle_state) in batch {
        tracing::debug!("lifecycle: {label} {instance_id} -> {lifecycle_state:?}");
        if let Some(client_id) = sink.send(instance_id, *lifecycle_state)
            && !clients.contains(&client_id)
        {
            clients.push(client_id);
        }
    }
    clients
}

fn flush_lifecycle_clients<S: LifecycleSink>(sink: &mut S, clients: &[S::ClientId]) {
    for client_id in clients {
        sink.flush(client_id);
    }
}

fn transition_incoming_widget_ids(scene: &SceneLayout) -> Vec<InstanceId> {
    scene
        .widgets
        .iter()
        .filter(|widget| widget.visible)
        .map(|widget| widget.instance_id.clone())
        .collect()
}

#[derive(Debug, Clone)]
struct TransitionWarmUp {
    started_at: Instant,
    widgets: HashMap<InstanceId, Option<NonZeroU64>>,
}

/// Whether the slide may start: every incoming widget has committed a
/// fresh frame since `transition_incoming` was sent.
///
/// Readiness requires the generation to *strictly* advance.
/// Valid restoration and decoding can take hundreds of milliseconds;
/// device profiling observed 615 ms even for responsive widgets.
/// `TRANSITION_WARM_UP_TIMEOUT` caps the warm-up.
/// This prevents indefinite stalls when a widget is crashed, respawning, or unresponsive.
/// The timeout may instead slide it in with a stale frame.
fn transition_warm_up_ready(
    warm_up: Option<&TransitionWarmUp>,
    now: Instant,
    latest_generation: impl Fn(&InstanceId) -> Option<NonZeroU64>,
) -> bool {
    let Some(warm_up) = warm_up else {
        return true;
    };
    if now.saturating_duration_since(warm_up.started_at) >= TRANSITION_WARM_UP_TIMEOUT {
        return true;
    }
    warm_up.widgets.iter().all(|(instance_id, before)| {
        latest_generation(instance_id).is_some_and(|current| Some(current) > *before)
    })
}

/// Whether every visible widget of `scene` is currently holding a buffer.
///
/// All rather than any: a combined scene with one half still bufferless slides
/// in showing black for that half, which is worse than waiting a moment.
fn scene_buffers_committed(
    scene: &SceneLayout,
    holds_buffer: impl Fn(&InstanceId) -> bool,
) -> bool {
    transition_incoming_widget_ids(scene)
        .iter()
        .all(holds_buffer)
}

fn emit_transition_incoming_for_target(
    state: &mut AppState,
    target: SceneTransitionTarget,
    now: Instant,
) -> Option<TransitionWarmUp> {
    let instance_ids = state
        .compositor
        .widgets
        .scene_at(target.to_index)
        .map(transition_incoming_widget_ids)
        .unwrap_or_default();
    if instance_ids.is_empty() {
        return None;
    }

    let widgets = instance_ids
        .iter()
        .map(|instance_id| {
            (
                instance_id.clone(),
                state.compositor.latest_widget_generation(instance_id),
            )
        })
        .collect();

    let mut sink = AppStateLifecycleSink {
        deck_widget_state: &mut state.compositor.deck_widget_state,
        display: &mut state.display,
        widget_buffers: &mut state.compositor.widget_buffers,
        invalidated_buffers: &mut state.compositor.invalidated_buffers,
    };
    emit_transition_incoming_batch(&instance_ids, &mut sink);
    Some(TransitionWarmUp {
        started_at: now,
        widgets,
    })
}

fn emit_transition_incoming_batch<S: LifecycleSink>(instance_ids: &[InstanceId], sink: &mut S) {
    let mut clients: Vec<S::ClientId> = Vec::new();
    for instance_id in instance_ids {
        tracing::debug!("transition_incoming: {instance_id}");
        if let Some(client_id) = sink.send_transition_incoming(instance_id)
            && !clients.contains(&client_id)
        {
            clients.push(client_id);
        }
    }
    for client_id in &clients {
        sink.flush(client_id);
    }
}

/// Clamp transitional states (Entering/Leaving) to their stable origins:
/// Entering -> Prepared (entered from Prepared), Leaving -> Visible (leaving from Visible).
/// Transitional states are only meaningful as deltas from a prior stable state,
/// which the widget never saw on initial emission.
fn clamp_initial_lifecycle(state: LifecycleState) -> LifecycleState {
    match state {
        LifecycleState::Entering => LifecycleState::Prepared,
        LifecycleState::Leaving => LifecycleState::Visible,
        LifecycleState::Dormant | LifecycleState::Prepared | LifecycleState::Visible => state,
        _ => panic!("BUG: LifecycleState enum only has 5 variants; all are explicitly covered"),
    }
}

/// Common tail of every scene mutation: invalidate the cached output and arm
/// the deferred lifecycle emission.
///
/// The lifecycle transitions are not sent here. Damaging the output queues a
/// compositor render of the committed scene; the transitions (and the dormant
/// buffer release) are flushed by [`emit_pending_lifecycle`] only after that
/// render finishes, so the host starts re-rendering after the compositor's GPU
/// work for the frame is done rather than racing it across the handoff.
fn after_scene_change(state: &mut AppState) {
    state.compositor.mark_output_damage();
    state.pending_lifecycle_emission = true;
    state.destinations_emptied_at = Some(Instant::now());
}

/// Drag-in-progress variant of [`after_scene_change`]: damage the output and
/// emit the lifecycle transitions immediately rather than deferring them.
///
/// A drag moves the active widget to `Leaving` and the drag-direction
/// neighbour to `Entering`; neither is a transition into `Dormant`, so the
/// emission carries no buffer release and the after-render ordering that
/// [`after_scene_change`] exists to enforce is not engaged. Emitting straight
/// away lets a `Visible` widget learn it is `Leaving` before the first drag
/// frame, so its animation loop stops driving renders that would otherwise
/// contend with the drag for the GPU.
///
/// If a deferred emission armed by a prior scene change has not flushed
/// yet, it may carry transitions into `Dormant`; folding those into this
/// inline path would send a buffer release before the after-render
/// ordering. Leave the emission armed instead — the deferred flush reads
/// the tracker at emission time, so it coalesces this drag's transitions.
fn after_drag_scene_update(state: &mut AppState) {
    state.compositor.mark_output_damage();
    if state.pending_lifecycle_emission {
        return;
    }
    let emission = emit_lifecycle_transitions(state);
    debug_assert!(
        emission.releases.is_empty(),
        "drag-in-progress lifecycle emission must not release buffers; \
         buffer releases are deferred until after render via after_scene_change",
    );
}

/// Flush the lifecycle transitions armed by [`after_scene_change`],
/// once the compositor has rendered a frame of the committed scene.
/// Returns what went out: nothing unless an emission is pending.
fn emit_pending_lifecycle(state: &mut AppState) -> Emission {
    if !state.pending_lifecycle_emission {
        return Emission::default();
    }
    state.pending_lifecycle_emission = false;
    emit_lifecycle_transitions(state)
}

fn handle_set_scene_cycling_suspended_command(state: &mut AppState, suspended: bool) {
    tracing::debug!(suspended, "scene cycling suspend gate changed");
    state.automatic_cycling.set_suspended(suspended);
    // Suspending has to undo a slide that is already running. Pausing alone
    // would leave the cycler saying "nothing is running" while the scene is
    // still half slid, with no timer left to finish the move.
    //
    // Resuming must not undo it. The night-mode watch also fires when the value
    // did not change, so a daytime schedule edit re-sends `false` — that must
    // not cut off a slide the user is watching.
    if suspended {
        state.cancel_automatic_transition_for_interruption();
    }
    // Work out the new phase from the flag. Resuming lifts only this gate, so
    // cycling the user switched off in settings stays off, and a slide or wait
    // already in progress keeps running.
    state.reevaluate_automatic_cycling(Instant::now());
}

fn handle_reset_to_first_scene_command(state: &mut AppState) {
    tracing::debug!("resetting to the first scene");
    let active_scene_before = (
        state.compositor.widgets.active_scene_id(),
        state.compositor.widgets.active_visible_widget_ids(),
    );
    state.discard_automatic_transition_for_scene_replacement();
    state.compositor.widgets.reset_to_first_scene();
    after_scene_change(state);
    emit_active_scene_changed_if_changed(state, &active_scene_before);
    state.reset_automatic_waiting(Instant::now());
}

fn handle_set_scene_cycling_config_command(
    state: &mut AppState,
    config: bmc::compositor::SceneCycling,
) {
    tracing::debug!(?config, "updating scene cycling config");
    state
        .automatic_cycling
        .set_config(SceneCyclingRuntimeConfig::from(config));
    state.reevaluate_automatic_cycling(Instant::now());
}

#[expect(clippy::too_many_lines, reason = "command dispatch")]
fn handle_command(state: &mut AppState, cmd: CompositorCommand) {
    match cmd {
        CompositorCommand::RegisterRetainedWidget {
            registration,
            applied,
        } => {
            state
                .compositor
                .deck_widget_state
                .register_retained_widget(registration);
            let _ = applied.send(());
        }
        CompositorCommand::ActivateWidget { key, applied } => {
            if state.compositor.deck_widget_state.activate_widget(key) {
                let _ = applied.send(());
            } else {
                tracing::warn!(%key, "cannot activate an unregistered widget");
            }
        }
        CompositorCommand::DeactivateWidget { key, applied } => {
            let instance_id = key.to_string();
            if state.compositor.deactivate_retained_widget(key) {
                reconcile_widget_cutoff(state, &instance_id);
            }
            let _ = applied.send(());
        }
        CompositorCommand::UnregisterRetainedWidget { key, applied } => {
            let instance_id = key.to_string();
            if state.compositor.unregister_retained_widget(key) {
                reconcile_widget_cutoff(state, &instance_id);
            }
            let _ = applied.send(());
        }
        CompositorCommand::SetActiveScene { layout } => {
            let active_scene_before = (
                state.compositor.widgets.active_scene_id(),
                state.compositor.widgets.active_visible_widget_ids(),
            );
            tracing::info!("Setting active scene with {} widgets", layout.widgets.len());
            for w in &layout.widgets {
                tracing::info!(
                    "  Scene widget: {} at ({}, {}) size {}x{} visible={}",
                    w.instance_id,
                    w.position.x,
                    w.position.y,
                    w.size.width,
                    w.size.height,
                    w.visible
                );
            }
            state.discard_automatic_transition_for_scene_replacement();
            state.compositor.widgets.set_active_scene(layout);
            after_scene_change(state);
            emit_active_scene_changed_if_changed(state, &active_scene_before);
            state.reset_automatic_waiting(Instant::now());
        }
        CompositorCommand::SetSceneCycling { scenes } => {
            let active_scene_before = (
                state.compositor.widgets.active_scene_id(),
                state.compositor.widgets.active_visible_widget_ids(),
            );
            tracing::info!("Setting scene cycling with {} scenes", scenes.len());
            state.discard_automatic_transition_for_scene_replacement();
            state.compositor.widgets.set_scene_cycling(scenes);
            after_scene_change(state);
            emit_active_scene_changed_if_changed(state, &active_scene_before);
            state.reset_automatic_waiting(Instant::now());
        }
        CompositorCommand::SetSceneCyclingConfig { config } => {
            handle_set_scene_cycling_config_command(state, config);
        }
        CompositorCommand::SetSceneCyclingSuspended { suspended } => {
            handle_set_scene_cycling_suspended_command(state, suspended);
        }
        CompositorCommand::ResetToFirstScene => handle_reset_to_first_scene_command(state),
        CompositorCommand::BroadcastSetting { setting } => {
            tracing::debug!("Broadcasting setting: {:?}", setting);
            state.compositor.localization.on_setting(&setting);
            state
                .compositor
                .deck_widget_state
                .broadcast_setting(&setting);
        }
        CompositorCommand::SetBrightness { value } => {
            state.compositor.settings.set_brightness(value);
        }
        CompositorCommand::SetWifiAp { ssid } => {
            state.compositor.settings.set_wifi_ap(ssid);
        }
        CompositorCommand::WifiScan { answer } => {
            state.compositor.wifi_setup.scan(&answer);
        }
        CompositorCommand::SetWifiSetupClient { joined } => {
            state.compositor.wifi_setup.set_setup_client(joined);
        }
        CompositorCommand::AnswerWifiJoin { join, answer } => {
            state.compositor.wifi_setup.answer_join(join, answer);
        }
        CompositorCommand::SetVolume { value } => {
            state.compositor.settings.set_volume(value);
        }
        CompositorCommand::SetNightMode { active, until } => {
            state.compositor.settings.set_night_mode(active, until);
        }
        CompositorCommand::SetUpgradeState { state: upgrade } => {
            state.compositor.upgrade.set(upgrade, Instant::now());
        }
        CompositorCommand::ClearUpgradeState => {
            state.compositor.upgrade.clear();
        }
        CompositorCommand::RestartDeclined { reason } => {
            state.compositor.settings.restart_declined(reason);
        }
        CompositorCommand::SetPackagesVersion { version } => {
            state.compositor.platform.set_packages_version(version);
        }
        CompositorCommand::SetScenes { scenes } => {
            state.compositor.scene_management.set_scenes(scenes);
        }
        CompositorCommand::SetInstalledWidgets {
            widgets,
            widget_room,
        } => {
            state
                .compositor
                .scene_management
                .set_installed_widgets(widgets, widget_room);
        }
        CompositorCommand::AnswerSceneRequest {
            ticket,
            outcome,
            scene_id,
        } => {
            state
                .compositor
                .scene_management
                .scene_result(ticket, outcome, scene_id);
        }
        CompositorCommand::SetAlarms { alarms } => {
            state.compositor.alarm_management.set_alarms(alarms);
        }
        CompositorCommand::AnswerAlarmEdit {
            ticket,
            outcome,
            id,
        } => {
            state
                .compositor
                .alarm_management
                .alarm_result(ticket, outcome, id);
        }
        CompositorCommand::AnswerDraftRing { ticket, ring_utc } => {
            state
                .compositor
                .alarm_management
                .draft_ring(ticket, ring_utc);
        }
        CompositorCommand::UpdateWidgetParams { key, params, files } => {
            tracing::debug!("Updating widget params: {key}");
            state
                .compositor
                .deck_widget_state
                .update_widget_params(key, params, files);
        }
        CompositorCommand::UpdateWidgetCredentials {
            key,
            credentials,
            secrets,
            changed,
        } => {
            tracing::debug!("Updating widget credentials: {key}");
            let retained_state_changed = state
                .compositor
                .deck_widget_state
                .update_widget_credentials(key, credentials, secrets);
            let _ = changed.send(retained_state_changed);
        }
        CompositorCommand::Shutdown => {
            tracing::info!("Shutdown command received");
            state.compositor.deck_widget_state.broadcast_shutdown();
            state.should_exit = true;
        }
        CompositorCommand::RingAlarm {
            time,
            period,
            label,
            snooze_allowed,
        } => {
            state
                .compositor
                .alarm
                .ring(&time, &period, &label, snooze_allowed);
            state.arm_alarm_fallback();
        }
        CompositorCommand::StopAlarm => {
            state.compositor.alarm.stop();
            state.cancel_alarm_fallback();
        }
        CompositorCommand::SetDeviceState { state: device } => {
            state.compositor.device_info.set_device_state(device);
        }
        CompositorCommand::SetSetupProgress { progress } => {
            state.compositor.device_info.set_setup_progress(progress);
        }
        CompositorCommand::SetAccessPoint { ap } => {
            state.compositor.device_info.set_access_point(ap);
        }
        CompositorCommand::ReportIp => {
            state.compositor.device_info.report_ip();
        }
        CompositorCommand::FinishSetupFailed => {
            state.compositor.device_info.finish_setup_failed();
        }
    }
}

fn reconcile_widget_cutoff(state: &mut AppState, instance_id: &InstanceId) {
    if state.connected_widgets.remove(instance_id) {
        let _ = state
            .connected_widgets_tx
            .send(state.connected_widgets.clone());
    }
}

fn emit_active_scene_changed_if_changed(
    state: &AppState,
    active_scene_before: &(Option<bmc::scene::SceneId>, Vec<InstanceId>),
) {
    let active_scene_after = (
        state.compositor.widgets.active_scene_id(),
        state.compositor.widgets.active_visible_widget_ids(),
    );
    if active_scene_before == &active_scene_after {
        return;
    }
    // `None` scene_id publishes `None` so a cleared active scene reaches
    // consumers too, not just transitions between scenes.
    let (scene_id, widget_ids) = active_scene_after;
    let value = scene_id.map(|scene_id| ActiveScene {
        scene_id,
        widget_ids,
    });
    let _ = state.active_scene_tx.send(value);
}

#[expect(
    clippy::too_many_lines,
    reason = "linear drain-and-forward dispatcher; one independent block per \
              compositor subsystem (widgets, actions, settings, alarm, status, Wi-Fi setup)"
)]
fn process_protocol_events(state: &mut AppState) {
    let mut connected_set_changed = false;
    let connected = state.compositor.deck_widget_state.drain_connected();
    let disconnected = state.compositor.deck_widget_state.drain_disconnected();
    for instance_id in &disconnected {
        tracing::info!("Widget disconnected: {}", instance_id);
    }
    if !connected.is_empty() {
        let lifecycle_states = state.compositor.emitted_lifecycle_states();
        let mut connect_clients: Vec<ClientId> = Vec::new();

        for instance_id in &connected {
            let lifecycle_state = clamp_initial_lifecycle(
                lifecycle_states
                    .get(instance_id)
                    .copied()
                    .unwrap_or(LifecycleState::Dormant),
            );
            match state
                .compositor
                .send_initial_lifecycle(instance_id, lifecycle_state)
            {
                Some(client_id) => {
                    if !connect_clients.contains(&client_id) {
                        connect_clients.push(client_id);
                    }
                }
                None => {
                    tracing::warn!(
                        "Widget {instance_id} connected without surface; \
                         deferring lifecycle({lifecycle_state:?}) to next emitter step"
                    );
                }
            }

            tracing::info!("Widget connected: {}", instance_id);
        }
        let mut sink = AppStateLifecycleSink {
            deck_widget_state: &mut state.compositor.deck_widget_state,
            display: &mut state.display,
            widget_buffers: &mut state.compositor.widget_buffers,
            invalidated_buffers: &mut state.compositor.invalidated_buffers,
        };
        flush_lifecycle_clients(&mut sink, &connect_clients);
    }

    let affected = connected
        .into_iter()
        .chain(disconnected)
        .collect::<BTreeSet<_>>();
    for instance_id in affected {
        let changed = if state
            .compositor
            .deck_widget_state
            .has_attachment(&instance_id)
        {
            state.connected_widgets.insert(instance_id)
        } else {
            state.connected_widgets.remove(&instance_id)
        };
        if changed {
            connected_set_changed = true;
        }
    }

    if connected_set_changed {
        let _ = state
            .connected_widgets_tx
            .send(state.connected_widgets.clone());
    }

    for (instance_id, payload) in state.compositor.deck_widget_state.drain_actions() {
        tracing::debug!("Widget {} action: {:?}", instance_id, payload);
        let _ = state.action_tx.send(WidgetAction {
            instance_id,
            payload,
        });
    }

    for action in state.compositor.settings.drain_actions() {
        use crate::compositor::settings::SettingsAction;
        let cmd = match action {
            SettingsAction::SetBrightness(value) => SettingsCommand::SetBrightness(value),
            SettingsAction::SetVolume(value) => SettingsCommand::SetVolume(value),
            SettingsAction::ToggleNightMode => SettingsCommand::ToggleNightMode,
            SettingsAction::Restart => SettingsCommand::Restart,
            SettingsAction::ReconfigureWifi => SettingsCommand::ReconfigureWifi,
        };
        if let Err(e) = state.settings_tx.send(cmd) {
            tracing::error!(
                ?e,
                "dropped settings command: action handler receiver closed"
            );
        }
    }

    if let Some(tag) = state.compositor.localization.take_request()
        && let Err(e) = state.settings_tx.send(SettingsCommand::SetLanguage(tag))
    {
        tracing::error!(?e, "dropped set_language: action handler receiver closed");
    }

    for action in state.compositor.alarm.drain_actions() {
        use crate::compositor::alarm::AlarmAction;
        let cmd = match action {
            AlarmAction::Dismiss => AlarmCommand::Dismiss,
            AlarmAction::Snooze => AlarmCommand::Snooze,
        };
        if let Err(e) = state.alarm_tx.send(cmd) {
            tracing::error!(?e, "dropped alarm command: action handler receiver closed");
        }
    }

    for cmd in state.compositor.scene_management.drain_commands() {
        if let Err(e) = state.scene_management_tx.send(cmd) {
            tracing::error!(?e, "dropped scene request: handler receiver closed");
            state.compositor.scene_management.refuse_undelivered(&e.0);
        }
    }

    for cmd in state.compositor.alarm_management.drain_commands() {
        if let Err(e) = state.alarm_management_tx.send(cmd) {
            tracing::error!(?e, "dropped alarm change: handler receiver closed");
            state.compositor.alarm_management.refuse_undelivered(&e.0);
        }
    }

    for cmd in state.compositor.wifi_setup.drain_commands() {
        if let Err(e) = state.wifi_setup_tx.send(cmd) {
            tracing::error!(?e, "dropped Wi-Fi setup command: handler receiver closed");
            state.compositor.wifi_setup.decline_undelivered(&e.0);
        }
    }

    for cmd in state.compositor.device_info.drain_commands() {
        if let Err(e) = state.device_info_tx.send(cmd) {
            tracing::error!(?e, "dropped device-info command: handler receiver closed");
            state.compositor.device_info.finish_setup_failed();
        }
    }

    // Status acks come from the tokio side, so they have no calloop wake
    // source of their own — they are drained here every loop iteration. The
    // loop iterates at least every `FRAME_CALLBACK_TICK` (the tick is
    // unconditional), so delivery is bounded to one tick; the channel is
    // unbounded, so nothing is dropped while queued. If the tick ever becomes
    // conditional, give this channel its own wake source instead.
    while let Ok(status) = state.status_rx.try_recv() {
        tracing::debug!(
            "Widget {} led_request_status: req={} status={:?}",
            status.instance_id,
            status.request_id,
            status.status
        );
        state.compositor.deck_widget_state.emit_led_request_status(
            &status.instance_id,
            status.request_id,
            status.status,
        );
    }
}

impl Compositor for EglCompositor {
    fn start(&self) -> Result<String, CompositorError> {
        {
            let display = self
                .wayland_display
                .lock()
                .expect("BUG: wayland_display lock poisoned");
            if display.is_some() {
                return Err(CompositorError::AlreadyStarted);
            }
        }

        let (ready_tx, ready_rx) = flume::bounded(1);

        let render_node = self
            .device_access
            .render_node()
            .map_or_else(|| self.profile.paths.render_node.clone(), Path::to_path_buf);
        let scanout_node = self.device_access.scanout_node().map_or_else(
            || self.profile.paths.scanout_node.clone(),
            Path::to_path_buf,
        );
        let seat_name = self.device_access.seat_name().to_owned();
        let has_explicit_input_nodes = self.device_access.has_explicit_input_nodes();
        let input_nodes = self.device_access.resolved_input_nodes();
        let profile = self.profile.clone();
        let headless = self.headless;
        let screen_visibility = self.screen_visibility.clone();
        let system_version = self.system_version.clone();
        let command_channel = self
            .command_channel
            .lock()
            .expect("BUG: command_channel lock poisoned")
            .take()
            .expect("BUG: command_channel already taken");
        let action_tx = self.action_tx.clone();
        let event_tx = self.event_tx.clone();
        let settings_tx = self.settings_tx.clone();
        let alarm_tx = self.alarm_tx.clone();
        let alarm_management_tx = self.alarm_management_tx.clone();
        let scene_management_tx = self.scene_management_tx.clone();
        let wifi_setup_tx = self.wifi_setup_tx.clone();
        let device_info_tx = self.device_info_tx.clone();
        let status_rx = self
            .status_rx
            .lock()
            .expect("BUG: status_rx lock poisoned")
            .take()
            .expect("BUG: status_rx already taken");
        let active_scene_tx = self.active_scene_tx.clone();
        let connected_widgets_tx = self.connected_widgets_tx.clone();
        let runtime = tokio::runtime::Handle::current();

        let handle = thread::Builder::new()
            .name("egl-compositor".to_owned())
            .spawn(move || {
                Self::run_compositor_loop(
                    &render_node,
                    &scanout_node,
                    &seat_name,
                    &input_nodes,
                    has_explicit_input_nodes,
                    &profile,
                    headless,
                    screen_visibility,
                    system_version,
                    command_channel,
                    action_tx,
                    event_tx,
                    settings_tx,
                    alarm_tx,
                    alarm_management_tx,
                    scene_management_tx,
                    wifi_setup_tx,
                    device_info_tx,
                    status_rx,
                    active_scene_tx,
                    connected_widgets_tx,
                    &runtime,
                    &ready_tx,
                );
            })
            .map_err(|e| CompositorError::ThreadError(e.to_string()))?;

        {
            let mut thread_handle = self
                .thread_handle
                .lock()
                .expect("BUG: thread handle lock poisoned");
            *thread_handle = Some(handle);
        }

        let socket_name = ready_rx
            .recv_timeout(COMPOSITOR_READY_TIMEOUT)
            .map_err(|_| {
                CompositorError::ThreadError("Timeout waiting for compositor to start".to_owned())
            })?
            .map_err(CompositorError::ThreadError)?;

        {
            let mut display = self
                .wayland_display
                .lock()
                .expect("BUG: wayland_display lock poisoned");
            *display = Some(socket_name.clone());
        }

        Ok(socket_name)
    }

    fn hardware_capabilities(&self) -> bmc_platform::HardwareCapabilities {
        self.profile.capabilities()
    }

    fn offers_languages(&self) -> bool {
        self.offers_languages
    }

    fn set_upgrade_state(
        &self,
        state: bmc::compositor::UpgradeRunSnapshot,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetUpgradeState { state })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn clear_upgrade_state(&self) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::ClearUpgradeState)
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn enqueue_register_widget(
        &self,
        registration: WidgetRegistration,
    ) -> Result<bmc::compositor::CompositorReceipt, CompositorError> {
        let (applied, receipt) = bmc::compositor::CompositorReceipt::pending("register widget");
        self.command_tx
            .send(CompositorCommand::RegisterRetainedWidget {
                registration,
                applied,
            })
            .map_err(|error| CompositorError::SendError(error.to_string()))?;
        Ok(receipt)
    }

    fn enqueue_activate_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<bmc::compositor::CompositorReceipt, CompositorError> {
        let (applied, receipt) = bmc::compositor::CompositorReceipt::pending("activate widget");
        self.command_tx
            .send(CompositorCommand::ActivateWidget { key, applied })
            .map_err(|error| CompositorError::SendError(error.to_string()))?;
        Ok(receipt)
    }

    fn enqueue_deactivate_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<bmc::compositor::CompositorReceipt, CompositorError> {
        let (applied, receipt) = bmc::compositor::CompositorReceipt::pending("deactivate widget");
        self.command_tx
            .send(CompositorCommand::DeactivateWidget { key, applied })
            .map_err(|error| CompositorError::SendError(error.to_string()))?;
        Ok(receipt)
    }

    fn enqueue_unregister_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<bmc::compositor::CompositorReceipt, CompositorError> {
        let (applied, receipt) = bmc::compositor::CompositorReceipt::pending("unregister widget");
        self.command_tx
            .send(CompositorCommand::UnregisterRetainedWidget { key, applied })
            .map_err(|error| CompositorError::SendError(error.to_string()))?;
        Ok(receipt)
    }

    fn set_active_scene(&self, layout: SceneLayout) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetActiveScene { layout })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn set_scene_cycling(&self, scenes: Vec<SceneLayout>) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetSceneCycling { scenes })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn set_scene_cycling_config(
        &self,
        config: bmc::compositor::SceneCycling,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetSceneCyclingConfig { config })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn set_scene_cycling_suspended(&self, suspended: bool) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetSceneCyclingSuspended { suspended })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn reset_to_first_scene(&self) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::ResetToFirstScene)
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_setting(&self, setting: SettingUpdate) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::BroadcastSetting { setting })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_brightness(&self, value: u8) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetBrightness { value })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_volume(&self, value: u8) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetVolume { value })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_night_mode(
        &self,
        active: bool,
        until: Option<&str>,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetNightMode {
                active,
                until: until.map(str::to_owned),
            })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_restart_declined(&self, reason: DeclineReason) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::RestartDeclined { reason })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_wifi_ap(&self, ssid: Option<String>) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetWifiAp { ssid })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_wifi_scan(&self, answer: WifiScanAnswer) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::WifiScan { answer })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_wifi_setup_client(&self, joined: bool) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetWifiSetupClient { joined })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn answer_wifi_join(
        &self,
        join: WifiJoinId,
        answer: WifiJoinAnswer,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::AnswerWifiJoin { join, answer })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_packages_version(&self, version: Option<String>) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetPackagesVersion { version })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_scenes(&self, scenes: Vec<SceneListItem>) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetScenes { scenes })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_installed_widgets(
        &self,
        widgets: Vec<InstalledWidgetItem>,
        widget_room: usize,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetInstalledWidgets {
                widgets,
                widget_room,
            })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn answer_scene_request(
        &self,
        ticket: SceneTicket,
        outcome: SceneOutcome,
        scene_id: Option<String>,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::AnswerSceneRequest {
                ticket,
                outcome,
                scene_id,
            })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_alarms(&self, alarms: Vec<AlarmListItem>) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetAlarms { alarms })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn answer_alarm_edit(
        &self,
        ticket: AlarmTicket,
        outcome: AlarmOutcome,
        id: Option<String>,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::AnswerAlarmEdit {
                ticket,
                outcome,
                id,
            })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn answer_draft_ring(
        &self,
        ticket: AlarmTicket,
        ring_utc: Option<u32>,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::AnswerDraftRing { ticket, ring_utc })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_alarm_ring(
        &self,
        time: String,
        period: String,
        label: String,
        snooze_allowed: bool,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::RingAlarm {
                time,
                period,
                label,
                snooze_allowed,
            })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_alarm_stop(&self) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::StopAlarm)
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_device_state(&self, state: BmcState) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetDeviceState { state })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_setup_progress(&self, progress: SetupProgress) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetSetupProgress { progress })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_access_point(&self, ap: Option<AccessPointInfo>) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::SetAccessPoint { ap })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_report_ip(&self) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::ReportIp)
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn broadcast_finish_setup_failed(&self) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::FinishSetupFailed)
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn update_widget_params(
        &self,
        key: WidgetInstanceKey,
        params: serde_json::Map<String, serde_json::Value>,
        files: BTreeMap<String, PathBuf>,
    ) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::UpdateWidgetParams { key, params, files })
            .map_err(|e| CompositorError::SendError(e.to_string()))
    }

    fn enqueue_update_widget_credentials(
        &self,
        key: WidgetInstanceKey,
        credentials: serde_json::Map<String, serde_json::Value>,
        secrets: bmc_widget_protocol::CredentialSecrets,
    ) -> Result<bmc::compositor::CredentialUpdateReceipt, CompositorError> {
        let (changed, receipt) = bmc::compositor::CredentialUpdateReceipt::pending();
        self.command_tx
            .send(CompositorCommand::UpdateWidgetCredentials {
                key,
                credentials,
                secrets,
                changed,
            })
            .map_err(|e| CompositorError::SendError(e.to_string()))?;
        Ok(receipt)
    }

    fn action_receiver(&self) -> mpsc::UnboundedReceiver<WidgetAction> {
        self.action_rx
            .lock()
            .expect("BUG: action_rx lock poisoned")
            .take()
            .expect("BUG: action_receiver already taken")
    }

    fn settings_receiver(&self) -> mpsc::UnboundedReceiver<SettingsCommand> {
        self.settings_rx
            .lock()
            .expect("BUG: settings_rx lock poisoned")
            .take()
            .expect("BUG: settings_receiver already taken")
    }

    fn alarm_receiver(&self) -> mpsc::UnboundedReceiver<AlarmCommand> {
        self.alarm_rx
            .lock()
            .expect("BUG: alarm_rx lock poisoned")
            .take()
            .expect("BUG: alarm_receiver already taken")
    }

    fn scene_management_receiver(&self) -> mpsc::UnboundedReceiver<SceneManagementCommand> {
        self.scene_management_rx
            .lock()
            .expect("BUG: scene_management_rx lock poisoned")
            .take()
            .expect("BUG: scene_management_receiver already taken")
    }

    fn alarm_management_receiver(&self) -> mpsc::UnboundedReceiver<AlarmManagementCommand> {
        self.alarm_management_rx
            .lock()
            .expect("BUG: alarm_management_rx lock poisoned")
            .take()
            .expect("BUG: alarm_management_receiver already taken")
    }

    fn wifi_setup_receiver(&self) -> mpsc::UnboundedReceiver<WifiSetupCommand> {
        self.wifi_setup_rx
            .lock()
            .expect("BUG: wifi_setup_rx lock poisoned")
            .take()
            .expect("BUG: wifi_setup_receiver already taken")
    }

    fn device_info_receiver(&self) -> mpsc::UnboundedReceiver<DeviceInfoCommand> {
        self.device_info_rx
            .lock()
            .expect("BUG: device_info_rx lock poisoned")
            .take()
            .expect("BUG: device_info_receiver already taken")
    }

    fn request_status_sender(&self) -> mpsc::UnboundedSender<LedRequestStatusEvent> {
        self.status_tx.clone()
    }

    fn subscribe_events(&self) -> broadcast::Receiver<CompositorEvent> {
        self.event_tx.subscribe()
    }

    fn active_scene_watch(&self) -> watch::Receiver<Option<ActiveScene>> {
        self.active_scene_tx.subscribe()
    }

    fn connected_widgets_watch(&self) -> watch::Receiver<BTreeSet<InstanceId>> {
        self.connected_widgets_tx.subscribe()
    }

    fn shutdown(&self) -> Result<(), CompositorError> {
        self.command_tx
            .send(CompositorCommand::Shutdown)
            .map_err(|e| CompositorError::SendError(e.to_string()))?;

        let handle = {
            let mut thread_handle = self
                .thread_handle
                .lock()
                .expect("BUG: thread handle lock poisoned");
            thread_handle.take()
        };

        if let Some(handle) = handle {
            let _ = handle.join();
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
