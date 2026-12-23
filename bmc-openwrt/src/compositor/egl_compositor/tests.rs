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

use super::{
    ALARM_FALLBACK_GRACE, AppState, CompositorState, EglCompositor, Emission, FlipState,
    FramePacing, GestureConfig, GestureState, Landing, LifecycleSink, LifecycleState, RedrawState,
    TRANSITION_WARM_UP_TIMEOUT, TouchOwner, TouchSlot, TransitionWarmUp, clamp_initial_lifecycle,
    dispatch_timeout, emit_lifecycle_batches, emit_lifecycle_transitions, emit_pending_lifecycle,
    emit_transition_incoming_batch, frame_in_flight, handle_command, process_protocol_events,
    scene_buffers_committed, transition_incoming_widget_ids, transition_warm_up_ready,
};
use crate::compositor::scene_cycling::{
    AnimatedTransition, AutomaticCycling, AutomaticCyclingPhase, PRE_TRANSITION_DURATION,
    SceneCyclingRuntimeConfig,
};
use crate::compositor::state::compositor_protocol_test::{
    TestClient, commit_frame, date_last_callbacks, dispatch_server, widget_after_its_first_callback,
};
use crate::compositor::{CompositorCommand, protocol::WidgetSurfaceUserData, state::ClientState};
use bmc::compositor::{
    Compositor, CompositorError, CompositorEvent, InstanceId, Position, SceneCycling,
    SceneCyclingTransition, SceneLayout, Size, UpgradeGeneration, UpgradeKind, UpgradeRunSnapshot,
    UpgradeRunStatus, WidgetConnectionMode, WidgetInstanceKey, WidgetPlacement, WidgetRegistration,
};
use bmc_platform::backlight::ScreenVisibility;
use bmc_widget_protocol::{
    ActionPayload, ViewportShape, WidgetInitialConfig,
    server::deck_widget_surface_v2::DeckWidgetSurfaceV2,
};
use smithay::backend::input::{
    AbsolutePositionEvent, Device, DeviceCapability, Event, InputBackend, InputEvent,
    TouchCancelEvent, TouchDownEvent, TouchEvent, TouchFrameEvent, TouchMotionEvent, TouchUpEvent,
    UnusedEvent,
};
use smithay::reexports::{
    calloop::EventLoop,
    wayland_server::{Display, ListeningSocket, Resource},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;

/// Panel visibility a test can flip *without* dispatching a command, which
/// is the whole point: the touch guard must track the hardware, not the
/// compositor's command queue.
#[derive(Debug)]
struct FakeScreenVisibility {
    visible: AtomicBool,
    readable: AtomicBool,
}

impl FakeScreenVisibility {
    fn new(visible: bool) -> Arc<Self> {
        Arc::new(Self {
            visible: AtomicBool::new(visible),
            readable: AtomicBool::new(true),
        })
    }

    fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::Relaxed);
    }

    fn fail_reads(&self) {
        self.readable.store(false, Ordering::Relaxed);
    }
}

impl ScreenVisibility for FakeScreenVisibility {
    fn is_visible(&self) -> anyhow::Result<bool> {
        if self.readable.load(Ordering::Relaxed) {
            Ok(self.visible.load(Ordering::Relaxed))
        } else {
            anyhow::bail!("simulated backlight read failure")
        }
    }
}

fn make_app_state_with_screen(screen: &Arc<FakeScreenVisibility>) -> AppState {
    let mut state = make_app_state();
    state.screen_visibility = Some(Arc::clone(screen) as Arc<dyn ScreenVisibility>);
    state
}

fn make_widget_config() -> WidgetInitialConfig {
    WidgetInitialConfig {
        width: 100,
        height: 100,
        viewport_shape: ViewportShape::Rectangular,
        display: bmc_widget_protocol::DisplayInfo::BMC100,
        params: serde_json::Map::new(),
        credentials: serde_json::Map::new(),
        credential_secrets: bmc_widget_protocol::CredentialSecrets::default(),
        files: BTreeMap::new(),
        token: "test-instance-2x1".to_owned(),
    }
}

fn make_test_socket_path() -> PathBuf {
    static NEXT_SOCKET_ID: AtomicU64 = AtomicU64::new(0);
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("BUG: system time should be after Unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join("bmc-openwrt-tests");
    std::fs::create_dir_all(&dir).expect("BUG: test socket directory should be creatable");
    let socket_id = NEXT_SOCKET_ID.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        "compositor-{timestamp}-{}-{socket_id}",
        std::process::id()
    ))
}

fn make_app_state() -> AppState {
    let event_loop: EventLoop<'static, AppState> =
        EventLoop::try_new().expect("BUG: test event loop should initialize");
    let display: Display<CompositorState> =
        Display::new().expect("BUG: test Wayland display should initialize");
    let compositor = CompositorState::new(
        &display,
        480,
        1280,
        480,
        1280,
        60_000,
        "test-seat",
        &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100),
    );
    let listening_socket = ListeningSocket::bind_absolute(make_test_socket_path())
        .expect("BUG: test Wayland socket should bind");
    let (action_tx, _) = mpsc::unbounded_channel();
    let (event_tx, _) = tokio::sync::broadcast::channel(64);
    let (settings_tx, _) = mpsc::unbounded_channel();
    let (alarm_tx, _) = mpsc::unbounded_channel();
    let (alarm_management_tx, _) = mpsc::unbounded_channel();
    let (scene_management_tx, _) = mpsc::unbounded_channel();
    let (wifi_setup_tx, _) = mpsc::unbounded_channel();
    let (device_info_tx, _) = mpsc::unbounded_channel();
    let (_status_tx, status_rx) = mpsc::unbounded_channel();
    let (active_scene_tx, _) = tokio::sync::watch::channel(None);
    let (connected_widgets_tx, _) = tokio::sync::watch::channel(std::collections::BTreeSet::new());

    AppState {
        display,
        compositor,
        scene_renderer: None,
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
        connected_widgets: std::collections::BTreeSet::new(),
        gesture: GestureState::with_config(GestureConfig {
            screen_height: Some(1280.0),
            ..GestureConfig::default()
        }),
        gesture_slot: None,
        active_touch_slots: HashSet::new(),
        touch_sequence_reported: false,
        screen_visibility: None,
        touch_owner: TouchOwner::default(),
        touch_frame_dirty: false,
        widget_touch_position: None,
        logical_width: 480,
        logical_height: 1280,
        touch_transform: bmc_platform::TouchTransform::Deg0,
        should_exit: false,
        redraw_state: RedrawState::Idle,
        frame_pacing: FramePacing::Half,
        pending_lifecycle_emission: false,
        loop_handle: event_loop.handle(),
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
    }
}

fn retained_registration() -> WidgetRegistration {
    let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
    WidgetRegistration {
        key,
        connection_mode: WidgetConnectionMode::Accepting,
        initial_config: make_widget_config(),
    }
}

#[test]
fn lifecycle_receipt_follows_queued_event_and_connected_watch_cutoff() {
    for unregister in [false, true] {
        let mut state = make_app_state();
        let registration = retained_registration();
        let key = registration.key;
        let instance_id = key.to_string();
        state
            .compositor
            .deck_widget_state
            .register_retained_widget(registration);
        let mut handle = state.display.handle();
        let (socket, _peer) =
            UnixStream::pair().expect("BUG: test Wayland socket pair should initialize");
        let client = handle
            .insert_client(socket, Arc::new(ClientState::default()))
            .expect("BUG: test Wayland client should register");
        let protocol_surface = client
            .create_resource::<DeckWidgetSurfaceV2, _, CompositorState>(
                &handle,
                1,
                WidgetSurfaceUserData {
                    instance_id: instance_id.clone(),
                },
            )
            .expect("BUG: test protocol surface should initialize");
        state
            .compositor
            .deck_widget_state
            .attach_protocol_surface_for_test(&instance_id, protocol_surface.clone());
        state
            .compositor
            .lifecycle
            .record_initial(&instance_id, LifecycleState::Visible);
        state
            .compositor
            .deck_widget_state
            .queue_connected_for_test(instance_id.clone());
        state
            .compositor
            .deck_widget_state
            .add_action(instance_id.clone(), ActionPayload::StopSound {});
        state.connected_widgets.insert(instance_id.clone());
        let _ = state
            .connected_widgets_tx
            .send(state.connected_widgets.clone());
        let connected_rx = state.connected_widgets_tx.subscribe();
        let (action_tx, mut action_rx) = mpsc::unbounded_channel();
        state.action_tx = action_tx;
        let mut event_rx = state.event_tx.subscribe();
        let (applied, mut receipt) = tokio::sync::oneshot::channel();

        let command = if unregister {
            CompositorCommand::UnregisterRetainedWidget { key, applied }
        } else {
            CompositorCommand::DeactivateWidget { key, applied }
        };
        handle_command(&mut state, command);

        assert_eq!(receipt.try_recv(), Ok(()));
        assert!(!protocol_surface.is_alive());
        assert_eq!(state.compositor.lifecycle.last_state(&instance_id), None);
        assert!(!connected_rx.borrow().contains(&instance_id));
        process_protocol_events(&mut state);
        assert!(action_rx.try_recv().is_err());
        assert!(event_rx.try_recv().is_err());
    }
}

#[test]
fn credential_receipt_follows_detached_retained_state_mutation() {
    let mut state = make_app_state();
    let registration = retained_registration();
    let key = registration.key;
    state
        .compositor
        .deck_widget_state
        .register_retained_widget(registration);
    let credentials = serde_json::json!({"pool": "account"})
        .as_object()
        .expect("BUG: test credentials must be an object")
        .clone();
    let (changed, mut receipt) = tokio::sync::oneshot::channel();

    handle_command(
        &mut state,
        CompositorCommand::UpdateWidgetCredentials {
            key,
            credentials: credentials.clone(),
            secrets: bmc_widget_protocol::CredentialSecrets::default(),
            changed,
        },
    );

    assert_eq!(receipt.try_recv(), Ok(true));
    let (changed, mut repeated_receipt) = tokio::sync::oneshot::channel();
    handle_command(
        &mut state,
        CompositorCommand::UpdateWidgetCredentials {
            key,
            credentials,
            secrets: bmc_widget_protocol::CredentialSecrets::default(),
            changed,
        },
    );
    assert_eq!(repeated_receipt.try_recv(), Ok(false));
}

#[test]
fn replacement_pass_keeps_connected_watch_and_emits_successor_lifecycle() {
    let mut state = make_app_state();
    let registration = retained_registration();
    let key = registration.key;
    let instance_id = key.to_string();
    state
        .compositor
        .deck_widget_state
        .register_retained_widget(registration.clone());
    let mut handle = state.display.handle();
    let make_surface = |handle: &mut smithay::reexports::wayland_server::DisplayHandle| {
        let (socket, peer) =
            UnixStream::pair().expect("BUG: test Wayland socket pair should initialize");
        let client = handle
            .insert_client(socket, Arc::new(ClientState::default()))
            .expect("BUG: test Wayland client should register");
        let surface = client
            .create_resource::<DeckWidgetSurfaceV2, _, CompositorState>(
                handle,
                1,
                WidgetSurfaceUserData {
                    instance_id: instance_id.clone(),
                },
            )
            .expect("BUG: test protocol surface should initialize");
        (surface, peer)
    };
    let (predecessor, _predecessor_peer) = make_surface(&mut handle);
    state
        .compositor
        .deck_widget_state
        .attach_protocol_surface_for_test(&instance_id, predecessor);
    let connected_rx = state.connected_widgets_tx.subscribe();
    state
        .compositor
        .deck_widget_state
        .queue_connected_for_test(instance_id.clone());
    process_protocol_events(&mut state);

    state.compositor.deck_widget_state.deactivate_widget(key);
    state
        .compositor
        .deck_widget_state
        .register_retained_widget(registration);
    let (successor, _successor_peer) = make_surface(&mut handle);
    state
        .compositor
        .deck_widget_state
        .attach_protocol_surface_for_test(&instance_id, successor);
    state
        .compositor
        .deck_widget_state
        .queue_connected_for_test(instance_id.clone());
    process_protocol_events(&mut state);

    assert!(connected_rx.borrow().contains(&instance_id));
    assert_eq!(
        state.compositor.lifecycle.last_state(&instance_id),
        Some(LifecycleState::Dormant),
        "replacement must receive its initial lifecycle in the same pass"
    );
}

#[test]
fn closed_command_channel_reports_enqueue_failure_before_a_receipt_exists() {
    let compositor = EglCompositor::new(
        bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100),
        true,
    );
    drop(
        compositor
            .command_channel
            .lock()
            .expect("BUG: command channel lock poisoned")
            .take(),
    );

    assert!(matches!(
        compositor
            .enqueue_activate_widget(WidgetInstanceKey::from(bmc::scene::WidgetId::generate())),
        Err(CompositorError::SendError(_))
    ));
}

#[tokio::test]
async fn missing_registration_leaves_activation_unapplied() {
    let mut state = make_app_state();
    let key = WidgetInstanceKey::from(bmc::scene::WidgetId::generate());
    let (applied, receipt) = bmc::compositor::CompositorReceipt::pending("activate widget");

    handle_command(
        &mut state,
        CompositorCommand::ActivateWidget { key, applied },
    );

    assert!(matches!(
        receipt.wait().await,
        Err(CompositorError::ReceiptDropped("activate widget"))
    ));
}

fn gen_nz(n: u64) -> std::num::NonZeroU64 {
    std::num::NonZeroU64::new(n).expect("BUG: test generation must be non-zero")
}

/// A scene holding `instance_ids` as visible widgets, for the readiness
/// gate — `test_scene` builds exactly one.
fn test_scene_with_widgets(instance_ids: &[&str]) -> SceneLayout {
    SceneLayout {
        scene_id: None,
        cycle_duration: None,
        combined: instance_ids.len() > 1,
        widgets: instance_ids
            .iter()
            .map(|instance_id| WidgetPlacement {
                instance_id: (*instance_id).to_owned(),
                position: Position { x: 0, y: 0 },
                size: Size {
                    width: 480,
                    height: 1280,
                },
                visible: true,
            })
            .collect(),
    }
}

fn test_scene(instance_id: &str) -> SceneLayout {
    SceneLayout {
        scene_id: None,
        cycle_duration: None,
        combined: false,
        widgets: vec![WidgetPlacement {
            instance_id: instance_id.to_owned(),
            position: Position { x: 0, y: 0 },
            size: Size {
                width: 480,
                height: 1280,
            },
            visible: true,
        }],
    }
}

fn test_scene_with_cycle_duration(instance_id: &str, duration: Duration) -> SceneLayout {
    SceneLayout {
        cycle_duration: Some(duration),
        ..test_scene(instance_id)
    }
}

fn cycling_config(enabled: bool) -> SceneCyclingRuntimeConfig {
    SceneCyclingRuntimeConfig {
        enabled,
        default_duration: Duration::from_secs(30),
        transition: SceneCyclingTransition::Slide,
    }
}

struct FakeTouchEvent {
    slot: TouchSlot,
    time: u64,
    x: f64,
    y: f64,
}

impl FakeTouchEvent {
    fn new(slot: u32, time_msec: u32) -> Self {
        Self {
            slot: TouchSlot::from(Some(slot)),
            time: u64::from(time_msec) * 1000,
            x: 1.0,
            y: 1.0,
        }
    }

    fn at_x(slot: u32, time_msec: u32, x: f64) -> Self {
        Self {
            x,
            ..Self::new(slot, time_msec)
        }
    }

    fn at(slot: u32, time_msec: u32, x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            ..Self::new(slot, time_msec)
        }
    }
}

/// An input backend whose touch events are [`FakeTouchEvent`]s,
/// so a test can hand `handle_input_event` what libinput would.
enum FakeBackend {}

impl InputBackend for FakeBackend {
    type Device = FakeTouchscreen;
    type KeyboardKeyEvent = UnusedEvent;
    type PointerAxisEvent = UnusedEvent;
    type PointerButtonEvent = UnusedEvent;
    type PointerMotionEvent = UnusedEvent;
    type PointerMotionAbsoluteEvent = UnusedEvent;
    type GestureSwipeBeginEvent = UnusedEvent;
    type GestureSwipeUpdateEvent = UnusedEvent;
    type GestureSwipeEndEvent = UnusedEvent;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;
    type TouchDownEvent = FakeTouchEvent;
    type TouchUpEvent = FakeTouchEvent;
    type TouchMotionEvent = FakeTouchEvent;
    type TouchCancelEvent = FakeTouchEvent;
    type TouchFrameEvent = FakeTouchEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;
    type SwitchToggleEvent = UnusedEvent;
    type SpecialEvent = UnusedEvent;
}

#[derive(PartialEq, Eq, Hash)]
struct FakeTouchscreen;

impl Device for FakeTouchscreen {
    fn id(&self) -> String {
        "fake-touchscreen".to_owned()
    }

    fn name(&self) -> String {
        "Fake touchscreen".to_owned()
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        capability == DeviceCapability::Touch
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<PathBuf> {
        None
    }
}

impl Event<FakeBackend> for FakeTouchEvent {
    fn time(&self) -> u64 {
        self.time
    }

    fn device(&self) -> FakeTouchscreen {
        FakeTouchscreen
    }
}

impl TouchEvent<FakeBackend> for FakeTouchEvent {
    fn slot(&self) -> TouchSlot {
        self.slot
    }
}

impl TouchDownEvent<FakeBackend> for FakeTouchEvent {}
impl TouchUpEvent<FakeBackend> for FakeTouchEvent {}
impl TouchMotionEvent<FakeBackend> for FakeTouchEvent {}
impl TouchCancelEvent<FakeBackend> for FakeTouchEvent {}
impl TouchFrameEvent<FakeBackend> for FakeTouchEvent {}

impl AbsolutePositionEvent<FakeBackend> for FakeTouchEvent {
    fn x(&self) -> f64 {
        self.x
    }

    fn y(&self) -> f64 {
        self.y
    }

    fn x_transformed(&self, _width: i32) -> f64 {
        self.x
    }

    fn y_transformed(&self, _height: i32) -> f64 {
        self.y
    }
}

#[test]
fn alarm_fallback_auto_dismisses_when_no_overlay() {
    let now = Instant::now();
    let mut state = make_app_state();
    // No overlay resources are bound in the test harness.
    state.compositor.alarm.ring("07:30", "", "", false);

    // First poll only records the no-overlay start; still within grace.
    assert!(state.on_alarm_fallback_tick(now));
    assert!(state.compositor.alarm.is_ringing());

    // Once grace has elapsed, the alarm auto-dismisses and polling stops.
    assert!(!state.on_alarm_fallback_tick(now + ALARM_FALLBACK_GRACE));
    assert!(!state.compositor.alarm.is_ringing());
    assert_eq!(
        state.compositor.alarm.drain_actions(),
        vec![crate::compositor::alarm::AlarmAction::Dismiss]
    );
}

#[test]
fn touch_dismisses_alarm_when_no_overlay() {
    let mut state = make_app_state();
    state.compositor.alarm.ring("07:30", "", "", false);

    state.on_touch_down(&FakeTouchEvent::new(0, 1));

    assert!(!state.compositor.alarm.is_ringing());
    assert_eq!(
        state.compositor.alarm.drain_actions(),
        vec![crate::compositor::alarm::AlarmAction::Dismiss]
    );
    // The touch was consumed, not routed into gesture arbitration.
    assert!(state.active_touch_slots.is_empty());
}

#[test]
fn touch_down_pauses_automatic_cycling() {
    let now = Instant::now();
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(true));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state.reset_automatic_waiting(now);

    state.on_touch_down(&FakeTouchEvent::new(0, 1));

    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
}

#[test]
fn touch_release_resets_waiting_deadline() {
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(true));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);

    state.on_touch_down(&FakeTouchEvent::new(0, 1));
    state.on_touch_up(&FakeTouchEvent::new(0, 2));

    let AutomaticCyclingPhase::WaitingForTimer { started_at } = state.automatic_cycling.phase()
    else {
        panic!("BUG: final touch release should reset automatic cycling to waiting");
    };
    assert_eq!(
        state
            .automatic_cycling
            .next_delay(started_at, Duration::from_secs(30)),
        Some(Duration::from_secs(30)),
    );
}

#[test]
fn touch_release_keeps_cycling_paused_until_secondary_slot_releases() {
    let now = Instant::now();
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(true));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state.reset_automatic_waiting(now);

    state.on_touch_down(&FakeTouchEvent::new(0, 1));
    state.on_touch_down(&FakeTouchEvent::new(1, 2));
    state.on_touch_up(&FakeTouchEvent::new(0, 3));

    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));

    state.on_touch_up(&FakeTouchEvent::new(1, 4));

    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::WaitingForTimer { .. }
    ));
}

#[test]
fn touch_cancel_clears_slots_and_resets_waiting_deadline() {
    let now = Instant::now();
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(true));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state.active_touch_slots.insert(TouchSlot::from(Some(1)));
    state.automatic_cycling.reset_waiting(now, 2, true);

    state.on_touch_cancel();

    assert!(state.active_touch_slots.is_empty());
    let AutomaticCyclingPhase::WaitingForTimer { started_at } = state.automatic_cycling.phase()
    else {
        panic!("BUG: touch cancel should reset automatic cycling to waiting");
    };
    assert_eq!(
        state
            .automatic_cycling
            .next_delay(started_at, Duration::from_secs(30)),
        Some(Duration::from_secs(30)),
    );
}

#[test]
fn edge_reveal_touch_cancel_clears_the_touch_state() {
    let mut state = make_app_state();
    state.touch_owner = TouchOwner::ScreenEdge;
    state.active_touch_slots.insert(TouchSlot::from(Some(1)));

    state.on_touch_cancel();

    assert_eq!(state.touch_owner, TouchOwner::default());
    assert!(state.active_touch_slots.is_empty());
}

#[test]
fn touch_pause_cancels_tracker_transition() {
    let now = Instant::now();
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(true));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next();

    state.pause_automatic_cycling_for_touch(now);

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
}

#[test]
fn automatic_transition_timer_tick_marks_output_damage() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state.compositor.clear_output_damage();
    let now = Instant::now();
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_transition(
        now,
        AnimatedTransition::Slide,
        state.compositor.widgets.screen_width(),
    );

    state.on_scene_cycling_timer(now + Duration::from_millis(16));

    assert!(state.compositor.needs_redraw());
}

#[test]
fn pre_transition_keeps_widget_animation_running_until_motion_starts() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    let now = Instant::now();
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(now);

    assert!(!state.widget_frame_callbacks_suppressed());

    state.automatic_cycling.enter_transition(
        now,
        AnimatedTransition::Slide,
        state.compositor.widgets.screen_width(),
    );

    assert!(state.widget_frame_callbacks_suppressed());
}

#[test]
fn manual_drag_suppresses_widget_animation() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);

    state.compositor.widgets.start_drag();
    state.compositor.widgets.update_drag(-100);

    assert!(state.widget_frame_callbacks_suppressed());

    state.compositor.widgets.end_drag(0.0, Instant::now());

    assert!(
        state.widget_frame_callbacks_suppressed(),
        "the settle keeps widget animation suppressed while the strip moves"
    );

    state.compositor.widgets.land_settle();

    assert!(!state.widget_frame_callbacks_suppressed());
}

#[test]
fn automatic_transition_finish_defers_lifecycle_until_rendered_frame() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    let now = Instant::now();
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_transition(
        now,
        AnimatedTransition::Slide,
        state.compositor.widgets.screen_width(),
    );
    state.compositor.clear_output_damage();
    let after_the_slide = now + Duration::from_secs(1);

    state.on_scene_cycling_timer(after_the_slide);

    assert!(state.pending_lifecycle_emission);
    assert!(state.compositor.needs_redraw());
}

#[test]
fn none_transition_commits_scene_straight_from_pre_transition() {
    let mut state = make_app_state();
    state
        .automatic_cycling
        .set_config(SceneCyclingRuntimeConfig {
            transition: SceneCyclingTransition::None,
            ..cycling_config(true)
        });
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    let now = Instant::now();
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(now);
    state.compositor.clear_output_damage();

    state.on_scene_cycling_timer(now + PRE_TRANSITION_DURATION);

    assert!(
        !state.compositor.widgets.automatic_transition_active(),
        "None transition must commit without an animated Transition phase"
    );
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::WaitingForTimer { .. }
    ));
    assert!(state.compositor.needs_redraw());
    assert!(state.pending_lifecycle_emission);
}

#[test]
fn cancelling_automatic_transition_restores_lifecycle_and_damages_output() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    let _ = emit_lifecycle_transitions(&mut state);
    state.compositor.clear_output_damage();

    state.pause_automatic_cycling_for_touch(Instant::now());

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(state.compositor.needs_redraw());
    let emission = state
        .compositor
        .lifecycle
        .step(&state.compositor.widgets.lifecycle_states());
    assert!(
        emission.is_empty(),
        "cancellation should emit restored lifecycle before returning"
    );
}

#[test]
fn cancelling_automatic_transition_with_four_scenes_restores_lifecycle_inline() {
    let mut state = make_app_state();
    state.compositor.widgets.set_scene_cycling(vec![
        test_scene("a"),
        test_scene("b"),
        test_scene("c"),
        test_scene("d"),
    ]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: four scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    let _ = emit_lifecycle_transitions(&mut state);
    state.compositor.clear_output_damage();

    state.pause_automatic_cycling_for_touch(Instant::now());

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(state.compositor.needs_redraw());
    assert!(!state.pending_lifecycle_emission);
    let emission = state
        .compositor
        .lifecycle
        .step(&state.compositor.widgets.lifecycle_states());
    assert!(
        emission.is_empty(),
        "cancellation should emit restored lifecycle before returning"
    );
}

#[test]
fn cancelling_automatic_transition_defers_when_emission_already_pending() {
    let mut state = make_app_state();
    state.compositor.widgets.set_scene_cycling(vec![
        test_scene("a"),
        test_scene("b"),
        test_scene("c"),
        test_scene("d"),
    ]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: four scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    let _ = emit_lifecycle_transitions(&mut state);
    state.compositor.clear_output_damage();

    // A prior scene change armed a deferred emission that has not flushed yet.
    state.pending_lifecycle_emission = true;

    state.pause_automatic_cycling_for_touch(Instant::now());

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(state.compositor.needs_redraw());
    assert!(
        state.pending_lifecycle_emission,
        "a cancel must leave a prior deferred emission armed, not clear it",
    );
    let emission = state
        .compositor
        .lifecycle
        .step(&state.compositor.widgets.lifecycle_states());
    assert!(
        !emission.is_empty(),
        "restored lifecycle must remain deferred for the post-render flush, not be emitted inline",
    );
}

#[test]
fn set_active_scene_discards_stale_transition_without_emitting_old_lifecycle() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    let _ = emit_lifecycle_transitions(&mut state);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    let _ = emit_lifecycle_transitions(&mut state);
    state.pending_transition_warm_up = Some(TransitionWarmUp {
        started_at: Instant::now(),
        widgets: HashMap::new(),
    });

    handle_command(
        &mut state,
        CompositorCommand::SetActiveScene {
            layout: test_scene("preview"),
        },
    );

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
    assert!(state.pending_transition_warm_up.is_none());
    assert_eq!(
        state.compositor.lifecycle.last_state(&"a".to_owned()),
        Some(LifecycleState::Leaving),
        "scene replacement must not emit a lifecycle rollback for the outgoing scene"
    );
    assert_eq!(
        state.compositor.lifecycle.last_state(&"b".to_owned()),
        Some(LifecycleState::Entering),
        "scene replacement must not wake the old transition target before removing it"
    );
}

#[test]
fn reset_to_first_scene_clears_stale_automatic_transition() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    state.pending_transition_warm_up = Some(TransitionWarmUp {
        started_at: Instant::now(),
        widgets: HashMap::new(),
    });

    handle_command(&mut state, CompositorCommand::ResetToFirstScene);

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(state.pending_transition_warm_up.is_none());
}

#[test]
fn set_scene_cycling_resets_stale_automatic_transition_phase() {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    state.pending_transition_warm_up = Some(TransitionWarmUp {
        started_at: Instant::now(),
        widgets: HashMap::new(),
    });

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCycling {
            scenes: vec![test_scene("a"), test_scene("b")],
        },
    );

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::WaitingForTimer { .. }
    ));
    assert!(
        state.pending_transition_warm_up.is_none(),
        "replacing scenes must complete interruption cleanup before clearing the widget transition"
    );
}

#[test]
fn reevaluation_cleans_up_a_transition_when_cycling_becomes_invalid() {
    let mut state = make_cycling_app_state();
    begin_automatic_slide(&mut state);
    state.pending_transition_warm_up = Some(TransitionWarmUp {
        started_at: Instant::now(),
        widgets: HashMap::new(),
    });
    state.automatic_cycling.set_suspended(true);

    state.reevaluate_automatic_cycling(Instant::now());

    assert!(
        !state.compositor.widgets.automatic_transition_active(),
        "cycling phase and tracker transition must leave motion together"
    );
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
    assert!(state.pending_transition_warm_up.is_none());
}

#[test]
fn set_scene_cycling_config_command_updates_automatic_duration() {
    let mut state = make_app_state();
    let duration = Duration::from_secs(7);

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingConfig {
            config: SceneCycling {
                automatic_cycling_default_duration: duration,
                ..SceneCycling::default()
            },
        },
    );

    assert_eq!(state.active_scene_cycle_duration(), duration);
}

#[test]
fn set_upgrade_state_command_installs_the_authoritative_snapshot() {
    let mut state = make_app_state();
    let snapshot = UpgradeRunSnapshot {
        generation: UpgradeGeneration::new(9),
        id: None,
        state: UpgradeRunStatus::Succeeded {
            kind: UpgradeKind::Firmware,
        },
    };

    handle_command(
        &mut state,
        CompositorCommand::SetUpgradeState {
            state: snapshot.clone(),
        },
    );

    assert_eq!(state.compositor.upgrade.current_snapshot(), Some(&snapshot));
}

#[test]
fn clear_upgrade_state_command_removes_the_authoritative_snapshot() {
    let mut state = make_app_state();
    state.compositor.upgrade.set(
        UpgradeRunSnapshot {
            generation: UpgradeGeneration::new(9),
            id: None,
            state: UpgradeRunStatus::Succeeded {
                kind: UpgradeKind::Firmware,
            },
        },
        Instant::now(),
    );

    handle_command(&mut state, CompositorCommand::ClearUpgradeState);

    assert_eq!(state.compositor.upgrade.current_snapshot(), None);
}

#[test]
fn active_scene_cycle_duration_prefers_scene_duration() {
    let mut state = make_app_state();
    let duration = Duration::from_secs(5);
    state.compositor.widgets.set_scene_cycling(vec![
        test_scene_with_cycle_duration("a", duration),
        test_scene("b"),
    ]);

    assert_eq!(state.active_scene_cycle_duration(), duration);
}

/// Records `send`/`release_buffers`/`flush` calls in order. `send`
/// and `release_buffers` return a synthetic per-instance `ClientId`
/// so the test can verify that the flush boundary between batches
/// refers to the same clients that received the preceding batch.
#[derive(Default)]
struct RecordingSink {
    events: Vec<RecordedEvent>,
}

#[derive(Debug, PartialEq, Eq)]
enum RecordedEvent {
    Send(InstanceId, LifecycleState),
    ReleaseBuffers(InstanceId),
    TransitionIncoming(InstanceId),
    Flush(String),
}

impl LifecycleSink for RecordingSink {
    type ClientId = String;
    fn send(&mut self, instance_id: &InstanceId, state: LifecycleState) -> Option<Self::ClientId> {
        self.events
            .push(RecordedEvent::Send(instance_id.clone(), state));
        Some(format!("client-{instance_id}"))
    }
    fn release_buffers(&mut self, instance_id: &InstanceId) -> Vec<Self::ClientId> {
        self.events
            .push(RecordedEvent::ReleaseBuffers(instance_id.clone()));
        vec![format!("client-{instance_id}")]
    }
    fn send_transition_incoming(&mut self, instance_id: &InstanceId) -> Option<Self::ClientId> {
        self.events
            .push(RecordedEvent::TransitionIncoming(instance_id.clone()));
        Some(format!("client-{instance_id}"))
    }
    fn flush(&mut self, client_id: &Self::ClientId) {
        self.events.push(RecordedEvent::Flush(client_id.clone()));
    }
}

#[test]
fn emit_releases_flushes_then_acquires_flushes() {
    let emission = Emission {
        releases: vec![
            (String::from("a"), LifecycleState::Dormant),
            (String::from("b"), LifecycleState::Dormant),
        ],
        acquires: vec![
            (String::from("c"), LifecycleState::Visible),
            (String::from("d"), LifecycleState::Prepared),
        ],
    };

    let mut sink = RecordingSink::default();
    emit_lifecycle_batches(&emission, &mut sink);

    assert_eq!(
        sink.events,
        vec![
            RecordedEvent::Send(String::from("a"), LifecycleState::Dormant),
            RecordedEvent::Send(String::from("b"), LifecycleState::Dormant),
            RecordedEvent::ReleaseBuffers(String::from("a")),
            RecordedEvent::ReleaseBuffers(String::from("b")),
            RecordedEvent::Flush(String::from("client-a")),
            RecordedEvent::Flush(String::from("client-b")),
            RecordedEvent::Send(String::from("c"), LifecycleState::Visible),
            RecordedEvent::Send(String::from("d"), LifecycleState::Prepared),
            RecordedEvent::Flush(String::from("client-c")),
            RecordedEvent::Flush(String::from("client-d")),
        ],
        "release sends and buffer releases must precede release flushes, \
         which must precede acquire sends — a host must observe \
         wl_buffer.release before any acquire lifecycle",
    );
}

#[test]
fn empty_release_batch_still_flushes_between_zero_releases_and_acquires() {
    // First-step case: nothing to release, but acquires still need
    // a flush after them. Asserts that no flush sneaks in *between*
    // an empty batch and the acquire sends.
    let emission = Emission {
        releases: vec![],
        acquires: vec![(String::from("a"), LifecycleState::Visible)],
    };

    let mut sink = RecordingSink::default();
    emit_lifecycle_batches(&emission, &mut sink);

    assert_eq!(
        sink.events,
        vec![
            RecordedEvent::Send(String::from("a"), LifecycleState::Visible),
            RecordedEvent::Flush(String::from("client-a")),
        ],
    );
}

#[test]
fn transition_incoming_batch_sends_then_flushes_affected_clients() {
    let mut sink = RecordingSink::default();
    emit_transition_incoming_batch(&[String::from("a"), String::from("b")], &mut sink);

    assert_eq!(
        sink.events,
        vec![
            RecordedEvent::TransitionIncoming(String::from("a")),
            RecordedEvent::TransitionIncoming(String::from("b")),
            RecordedEvent::Flush(String::from("client-a")),
            RecordedEvent::Flush(String::from("client-b")),
        ],
    );
}

#[test]
fn transition_incoming_widget_ids_include_only_visible_widgets() {
    let scene = SceneLayout {
        scene_id: None,
        cycle_duration: None,
        combined: false,
        widgets: vec![
            WidgetPlacement {
                instance_id: String::from("visible"),
                position: Position { x: 0, y: 0 },
                size: Size {
                    width: 480,
                    height: 1280,
                },
                visible: true,
            },
            WidgetPlacement {
                instance_id: String::from("hidden"),
                position: Position { x: 0, y: 0 },
                size: Size {
                    width: 480,
                    height: 1280,
                },
                visible: false,
            },
        ],
    };

    assert_eq!(
        transition_incoming_widget_ids(&scene),
        vec![String::from("visible")]
    );
}

/// The ceiling stands in for "the destination has had time to commit",
/// and suppression empties the destinations without a scene change.
/// Left timed from the scene change, a blocker mapping over a
/// long-settled scene leaves it already expired, and the next swipe
/// is admitted onto a destination with nothing to show.
#[test]
fn the_drag_ceiling_restarts_when_neighbour_suppression_ends() {
    let mut state = make_app_state();
    let long_ago = Instant::now()
        .checked_sub(TRANSITION_WARM_UP_TIMEOUT * 4)
        .expect("BUG: the test clock must reach four ceilings back");
    state.destinations_emptied_at = Some(long_ago);
    state.last_neighbors_suppressed = true;

    state.apply_neighbors_suppressed(false, Instant::now());

    let restarted = state
        .destinations_emptied_at
        .expect("BUG: the ceiling must still be armed");
    assert!(
        restarted > long_ago,
        "the neighbours owe a buffer each from here, not from the last scene change"
    );
}

/// Only the end of suppression restarts it. While a blocker is up the
/// drag is refused outright, and moving the clock then would only delay
/// the ceiling that starts when the neighbours come back.
#[test]
fn entering_neighbour_suppression_leaves_the_drag_ceiling_alone() {
    let mut state = make_app_state();
    let armed = Instant::now()
        .checked_sub(TRANSITION_WARM_UP_TIMEOUT / 2)
        .expect("BUG: the test clock must reach half a ceiling back");
    state.destinations_emptied_at = Some(armed);
    state.last_neighbors_suppressed = false;

    state.apply_neighbors_suppressed(true, Instant::now());

    assert_eq!(state.destinations_emptied_at, Some(armed));
}

#[test]
fn transition_warm_up_waits_for_target_widget_commit() {
    let started_at = Instant::now();
    let warm_up = TransitionWarmUp {
        started_at,
        widgets: HashMap::from([(String::from("incoming"), Some(gen_nz(7)))]),
    };

    assert!(!transition_warm_up_ready(
        Some(&warm_up),
        started_at + Duration::from_millis(100),
        |id| {
            assert_eq!(id, "incoming");
            Some(gen_nz(7))
        },
    ));
    assert!(transition_warm_up_ready(
        Some(&warm_up),
        started_at + Duration::from_millis(100),
        |_| Some(gen_nz(8)),
    ));
}

/// A combined scene slides in with one half black if the gate settles for
/// "any widget has a buffer", so every visible one has to hold one.
#[test]
fn a_scene_is_ready_only_once_every_visible_widget_holds_a_buffer() {
    let scene = test_scene_with_widgets(&["left", "right"]);
    let ids = transition_incoming_widget_ids(&scene);
    assert_eq!(ids.len(), 2, "the fixture must have two visible widgets");

    assert!(
        !scene_buffers_committed(&scene, |id| *id == ids[0]),
        "one of two is not ready"
    );
    assert!(scene_buffers_committed(&scene, |_| true));
}

/// A scene whose widgets are all hidden has nothing to wait for; refusing
/// on it would lock that direction until the ceiling every time.
#[test]
fn a_scene_with_no_visible_widgets_is_ready() {
    let scene = test_scene_with_widgets(&[]);
    assert!(scene_buffers_committed(&scene, |_| false));
}

#[test]
fn transition_warm_up_allows_one_second_for_a_slow_widget() {
    let started_at = Instant::now();
    let warm_up = TransitionWarmUp {
        started_at,
        widgets: HashMap::from([(String::from("incoming"), Some(gen_nz(7)))]),
    };

    assert!(!transition_warm_up_ready(
        Some(&warm_up),
        started_at + Duration::from_millis(999),
        |_| Some(gen_nz(7)),
    ));
    assert!(transition_warm_up_ready(
        Some(&warm_up),
        started_at + Duration::from_secs(1),
        |_| Some(gen_nz(7)),
    ));
}

#[test]
fn same_client_across_release_and_acquire_is_flushed_in_each_batch() {
    // A widget that releases (Visible -> Dormant) and a different
    // widget that acquires (Dormant -> Visible) on the same client
    // connection: the client must be flushed in the release batch
    // before it sees any acquire send, so the pool can be reclaimed.
    struct SingleClientSink {
        events: Vec<RecordedEvent>,
    }
    impl LifecycleSink for SingleClientSink {
        type ClientId = String;
        fn send(
            &mut self,
            instance_id: &InstanceId,
            state: LifecycleState,
        ) -> Option<Self::ClientId> {
            self.events
                .push(RecordedEvent::Send(instance_id.clone(), state));
            Some(String::from("shared-client"))
        }
        fn release_buffers(&mut self, instance_id: &InstanceId) -> Vec<Self::ClientId> {
            self.events
                .push(RecordedEvent::ReleaseBuffers(instance_id.clone()));
            vec![String::from("shared-client")]
        }
        fn send_transition_incoming(&mut self, instance_id: &InstanceId) -> Option<Self::ClientId> {
            self.events
                .push(RecordedEvent::TransitionIncoming(instance_id.clone()));
            Some(String::from("shared-client"))
        }
        fn flush(&mut self, client_id: &Self::ClientId) {
            self.events.push(RecordedEvent::Flush(client_id.clone()));
        }
    }

    let emission = Emission {
        releases: vec![(String::from("a"), LifecycleState::Dormant)],
        acquires: vec![(String::from("b"), LifecycleState::Visible)],
    };

    let mut sink = SingleClientSink { events: Vec::new() };
    emit_lifecycle_batches(&emission, &mut sink);

    let flush_after_release = sink
        .events
        .iter()
        .position(|e| matches!(e, RecordedEvent::Flush(_)))
        .expect("BUG: release flush should be recorded");
    let acquire_send = sink
        .events
        .iter()
        .position(|e| {
            matches!(
                e,
                RecordedEvent::Send(id, LifecycleState::Visible) if id == "b"
            )
        })
        .expect("BUG: acquire send should be recorded");
    assert!(
        flush_after_release < acquire_send,
        "release flush must happen before acquire send for the same client; \
         otherwise the host can't reclaim the pool buffer before the new one is requested",
    );
}

#[test]
fn buffer_release_for_unreachable_widget_is_flushed_before_acquires() {
    // A widget removed from the scene-cycling list has no surface to
    // send lifecycle to (`send` returns None), but the compositor may
    // still hold its buffers. The wl_buffer.release client must be
    // flushed before any acquire send, or the acquiring slot can
    // allocate while the dormant slot's buffer is still held.
    struct NoSendSink {
        events: Vec<RecordedEvent>,
    }
    impl LifecycleSink for NoSendSink {
        type ClientId = String;
        fn send(
            &mut self,
            instance_id: &InstanceId,
            state: LifecycleState,
        ) -> Option<Self::ClientId> {
            self.events
                .push(RecordedEvent::Send(instance_id.clone(), state));
            None
        }
        fn release_buffers(&mut self, instance_id: &InstanceId) -> Vec<Self::ClientId> {
            self.events
                .push(RecordedEvent::ReleaseBuffers(instance_id.clone()));
            vec![String::from("buffer-client")]
        }
        fn send_transition_incoming(&mut self, instance_id: &InstanceId) -> Option<Self::ClientId> {
            self.events
                .push(RecordedEvent::TransitionIncoming(instance_id.clone()));
            None
        }
        fn flush(&mut self, client_id: &Self::ClientId) {
            self.events.push(RecordedEvent::Flush(client_id.clone()));
        }
    }

    let emission = Emission {
        releases: vec![(String::from("a"), LifecycleState::Dormant)],
        acquires: vec![(String::from("b"), LifecycleState::Visible)],
    };

    let mut sink = NoSendSink { events: Vec::new() };
    emit_lifecycle_batches(&emission, &mut sink);

    assert_eq!(
        sink.events,
        vec![
            RecordedEvent::Send(String::from("a"), LifecycleState::Dormant),
            RecordedEvent::ReleaseBuffers(String::from("a")),
            RecordedEvent::Flush(String::from("buffer-client")),
            RecordedEvent::Send(String::from("b"), LifecycleState::Visible),
        ],
    );
}

#[test]
fn queued_redraw_without_pending_flip_retries_immediately() {
    assert_eq!(dispatch_timeout(RedrawState::Queued), Some(Duration::ZERO));
}

#[test]
fn queued_redraw_with_pending_flip_waits_for_events() {
    assert_eq!(
        dispatch_timeout(RedrawState::WaitingForVblank {
            redraw_queued: true,
        }),
        None
    );
}

#[test]
fn idle_state_waits_for_events() {
    assert_eq!(dispatch_timeout(RedrawState::Idle), None);
}

#[test]
fn queued_redraw_during_vblank_wait_is_retained() {
    assert_eq!(
        RedrawState::WaitingForVblank {
            redraw_queued: false,
        }
        .queue(),
        RedrawState::WaitingForVblank {
            redraw_queued: true
        }
    );
}

#[test]
fn vblank_promotes_waiting_redraw_to_queued() {
    assert_eq!(
        RedrawState::WaitingForVblank {
            redraw_queued: true
        }
        .on_vblank(false),
        RedrawState::Queued
    );
}

#[test]
fn vblank_without_new_work_returns_to_idle() {
    assert_eq!(
        RedrawState::WaitingForVblank {
            redraw_queued: false,
        }
        .on_vblank(false),
        RedrawState::Idle
    );
}

#[test]
fn no_frame_is_coming_once_a_flip_lands_with_nothing_queued() {
    assert!(!RedrawState::on_frame_submitted().frame_coming(false, false));
}

#[test]
fn at_half_rate_no_frame_is_in_flight() {
    assert!(!frame_in_flight(
        FramePacing::Half,
        RedrawState::on_frame_submitted(),
        FlipState::Pending,
        false
    ));
}

#[test]
fn at_panel_rate_no_frame_is_in_flight_once_the_flip_landed() {
    assert!(!frame_in_flight(
        FramePacing::Panel,
        RedrawState::Idle,
        FlipState::Landed,
        false
    ));
}

#[test]
fn at_panel_rate_a_redraw_queued_behind_a_landed_flip_is_a_frame_in_flight() {
    assert!(frame_in_flight(
        FramePacing::Panel,
        RedrawState::WaitingForVblank {
            redraw_queued: true
        },
        FlipState::Landed,
        false
    ));
}

#[test]
fn at_panel_rate_a_rendered_frame_is_in_flight_until_its_flip_lands() {
    assert!(frame_in_flight(
        FramePacing::Panel,
        RedrawState::after_render(true),
        FlipState::Pending,
        false
    ));
}

#[test]
fn at_panel_rate_a_commit_after_a_landed_flip_is_a_frame_in_flight() {
    assert!(frame_in_flight(
        FramePacing::Panel,
        RedrawState::after_render(true),
        FlipState::Landed,
        true
    ));
}

#[test]
fn at_panel_rate_renders_that_keep_failing_leave_the_callbacks_to_the_tick() {
    assert!(!frame_in_flight(
        FramePacing::Panel,
        RedrawState::after_render(false),
        FlipState::Landed,
        true
    ));
}

#[test]
fn at_panel_rate_a_queued_render_is_a_frame_in_flight() {
    assert!(frame_in_flight(
        FramePacing::Panel,
        RedrawState::Queued,
        FlipState::Landed,
        false
    ));
}

#[test]
fn a_failed_render_is_retried_on_the_next_pass() {
    assert_eq!(
        RedrawState::RenderFailed.on_vblank(false),
        RedrawState::Queued
    );
}

#[test]
fn without_a_renderer_uncleared_damage_is_no_frame_in_flight() {
    assert!(!frame_in_flight(
        FramePacing::Panel,
        RedrawState::Idle,
        FlipState::NoOutput,
        true
    ));
}

/// When a widget's last callback was long enough ago for its next to pass any floor.
fn past_any_floor() -> Instant {
    Instant::now()
        .checked_sub(Duration::from_secs(1))
        .expect("BUG: the monotonic clock has run for over a second")
}

/// When a widget's last callback was recent enough for any floor to hold its next back.
fn within_any_floor() -> Instant {
    Instant::now() + Duration::from_secs(3_600)
}

/// A widget that had its first callback and has committed another frame since.
fn widget_owed_a_callback(
    state: &mut AppState,
) -> (
    wayland_client::Connection,
    wayland_client::EventQueue<TestClient>,
) {
    let (conn, queue, surface, buffer) =
        widget_after_its_first_callback(&mut state.display, &mut state.compositor);
    commit_frame(&surface, &buffer, &queue);
    dispatch_server(&mut state.display, &mut state.compositor, &conn);
    (conn, queue)
}

#[test]
fn a_flip_at_panel_rate_sends_a_widget_its_callback() {
    let mut state = make_app_state();
    state.frame_pacing = FramePacing::Panel;
    let _client = widget_owed_a_callback(&mut state);
    date_last_callbacks(&mut state.compositor, within_any_floor());
    state.compositor.mark_widgets_rendered();

    state.on_page_flip();

    assert!(state.compositor.pending_frame_callbacks.is_empty());
}

#[test]
fn a_flip_at_panel_rate_leaves_a_commit_not_yet_rendered_to_the_next_flip() {
    let mut state = make_app_state();
    state.frame_pacing = FramePacing::Panel;
    let (conn, queue, surface, buffer) =
        widget_after_its_first_callback(&mut state.display, &mut state.compositor);
    commit_frame(&surface, &buffer, &queue);
    dispatch_server(&mut state.display, &mut state.compositor, &conn);
    state.compositor.mark_widgets_rendered();
    commit_frame(&surface, &buffer, &queue);
    dispatch_server(&mut state.display, &mut state.compositor, &conn);

    state.on_page_flip();
    assert_eq!(
        state.compositor.pending_frame_callbacks.len(),
        1,
        "the flip answers the rendered commit and holds the newer one"
    );

    state.compositor.mark_widgets_rendered();
    state.on_page_flip();
    assert!(state.compositor.pending_frame_callbacks.is_empty());
}

#[test]
fn a_flip_at_panel_rate_holds_callbacks_back_during_a_transition() {
    let mut state = make_app_state();
    state.frame_pacing = FramePacing::Panel;
    let _client = widget_owed_a_callback(&mut state);
    state.compositor.mark_widgets_rendered();
    state.automatic_cycling.enter_transition(
        Instant::now(),
        AnimatedTransition::Slide,
        state.compositor.widgets.screen_width(),
    );

    state.on_page_flip();

    assert_eq!(state.compositor.pending_frame_callbacks.len(), 1);
}

#[test]
fn a_flip_at_half_rate_leaves_the_callback_to_the_tick() {
    let mut state = make_app_state();
    let _client = widget_owed_a_callback(&mut state);
    date_last_callbacks(&mut state.compositor, past_any_floor());
    state.compositor.mark_widgets_rendered();

    state.on_page_flip();

    assert_eq!(state.compositor.pending_frame_callbacks.len(), 1);
}

#[test]
fn at_half_rate_the_tick_holds_a_widgets_next_callback_back() {
    let mut state = make_app_state();
    let _client = widget_owed_a_callback(&mut state);
    date_last_callbacks(&mut state.compositor, within_any_floor());

    state.send_widget_frame_callbacks_unless_in_flight(FlipState::NoOutput);

    assert_eq!(state.compositor.pending_frame_callbacks.len(), 1);
}

#[test]
fn at_half_rate_the_tick_sends_a_callback_once_the_floor_has_passed() {
    let mut state = make_app_state();
    let _client = widget_owed_a_callback(&mut state);
    date_last_callbacks(&mut state.compositor, past_any_floor());

    state.send_widget_frame_callbacks_unless_in_flight(FlipState::NoOutput);

    assert!(state.compositor.pending_frame_callbacks.is_empty());
}

#[test]
fn at_panel_rate_the_tick_leaves_the_callback_to_a_pending_flip() {
    let mut state = make_app_state();
    state.frame_pacing = FramePacing::Panel;
    state.redraw_state = RedrawState::on_frame_submitted();
    let _client = widget_owed_a_callback(&mut state);
    state.compositor.clear_output_damage();

    state.send_widget_frame_callbacks_unless_in_flight(FlipState::Pending);

    assert_eq!(state.compositor.pending_frame_callbacks.len(), 1);
}

#[test]
fn at_panel_rate_the_tick_sends_the_callback_with_no_frame_coming() {
    let mut state = make_app_state();
    state.frame_pacing = FramePacing::Panel;
    let _client = widget_owed_a_callback(&mut state);
    date_last_callbacks(&mut state.compositor, within_any_floor());
    state.compositor.clear_output_damage();

    state.send_widget_frame_callbacks_unless_in_flight(FlipState::Landed);

    assert!(state.compositor.pending_frame_callbacks.is_empty());
}

#[test]
fn at_panel_rate_the_tick_leaves_a_commit_not_yet_rendered_to_its_flip() {
    let mut state = make_app_state();
    state.frame_pacing = FramePacing::Panel;
    let _client = widget_owed_a_callback(&mut state);

    state.send_widget_frame_callbacks_unless_in_flight(FlipState::Landed);

    assert_eq!(state.compositor.pending_frame_callbacks.len(), 1);
}

fn transition_in_progress() -> AppState {
    let mut state = make_app_state();
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_transition(
        Instant::now(),
        AnimatedTransition::Slide,
        state.compositor.widgets.screen_width(),
    );
    state
}

#[test]
fn a_flip_during_a_transition_draws_the_next_frame() {
    let mut state = transition_in_progress();
    state.compositor.clear_output_damage();

    state.on_page_flip();

    assert!(state.compositor.needs_redraw());
}

#[test]
fn a_flip_outside_motion_draws_nothing() {
    let mut state = make_app_state();
    state.compositor.clear_output_damage();

    state.on_page_flip();

    assert!(!state.compositor.needs_redraw());
}

#[test]
fn clamp_initial_lifecycle_maps_entering_to_prepared_and_leaving_to_visible() {
    use LifecycleState::*;
    assert_eq!(clamp_initial_lifecycle(Entering), Prepared);
    assert_eq!(clamp_initial_lifecycle(Leaving), Visible);
    assert_eq!(clamp_initial_lifecycle(Dormant), Dormant);
    assert_eq!(clamp_initial_lifecycle(Prepared), Prepared);
    assert_eq!(clamp_initial_lifecycle(Visible), Visible);
}

#[test]
fn settings_receiver_receives_compositor_settings_commands() {
    use bmc::compositor::{Compositor, SettingsCommand};
    use bmc_platform::{HardwareProfile, Product};

    let compositor = super::EglCompositor::new(HardwareProfile::for_product(Product::Bmc100), true);
    let mut rx = compositor.settings_receiver();

    compositor
        .settings_tx
        .send(SettingsCommand::SetBrightness(42))
        .expect("BUG: settings receiver should be alive in this test");

    assert!(matches!(
        rx.try_recv(),
        Ok(SettingsCommand::SetBrightness(42))
    ));
}

#[test]
fn a_wifi_setup_request_reaches_bmc_on_the_next_loop_pass() {
    use bmc::compositor::WifiSetupCommand;

    let mut state = make_app_state();
    let (wifi_setup_tx, mut wifi_setup_rx) = mpsc::unbounded_channel();
    state.wifi_setup_tx = wifi_setup_tx;
    state
        .compositor
        .wifi_setup
        .pending_commands
        .push(WifiSetupCommand::Scan);

    super::process_protocol_events(&mut state);

    assert_eq!(wifi_setup_rx.try_recv(), Ok(WifiSetupCommand::Scan));
}

#[test]
fn an_alarm_change_reaches_bmc_on_the_next_loop_pass() {
    use bmc::compositor::{AlarmEdit, AlarmManagementCommand, AlarmTicket};

    let mut state = make_app_state();
    let (alarm_management_tx, mut alarm_management_rx) = mpsc::unbounded_channel();
    state.alarm_management_tx = alarm_management_tx;
    let change = AlarmManagementCommand::Edit {
        ticket: AlarmTicket(1),
        edit: AlarmEdit::Remove {
            id: "morning".to_owned(),
        },
    };
    state
        .compositor
        .alarm_management
        .pending_commands
        .push(change.clone());

    super::process_protocol_events(&mut state);

    assert_eq!(alarm_management_rx.try_recv(), Ok(change));
}

/// Cycling enabled, two scenes, sitting on scene 1 and waiting to cycle.
fn make_cycling_app_state() -> AppState {
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(true));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);
    state.compositor.widgets.set_active_scene_index(1);
    state.reevaluate_automatic_cycling(Instant::now());
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::WaitingForTimer { .. }
    ));
    state.compositor.clear_output_damage();
    state
}

#[test]
fn suspend_pauses_cycling_without_moving_the_scene() {
    // The night-mode fix: cycling stops as soon as night mode starts, while
    // the panel is still lit, so it must not yank the visible scene around.
    let mut state = make_cycling_app_state();

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: true },
    );

    assert!(
        matches!(
            state.automatic_cycling.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ),
        "night mode must stop cycling immediately"
    );
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()],
        "suspending must leave the lit panel on the scene it was showing"
    );
}

/// Put `state` into a running slide, the way the cycling timer would.
fn begin_automatic_slide(state: &mut AppState) {
    state
        .compositor
        .widgets
        .begin_automatic_transition_to_next()
        .expect("BUG: two scenes should have an automatic transition target");
    state.automatic_cycling.enter_pre_transition(Instant::now());
    let _ = emit_lifecycle_transitions(state);
}

#[test]
fn suspending_mid_slide_reverts_the_slide() {
    // Night mode can start while a slide is running. Without the undo the
    // scene is left half slid, with nothing left to finish the move.
    let mut state = make_cycling_app_state();
    begin_automatic_slide(&mut state);

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: true },
    );

    assert!(
        !state.compositor.widgets.automatic_transition_active(),
        "suspending must revert an in-flight slide, not strand it"
    );
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()],
        "reverting a slide must restore the scene it started from"
    );
}

#[test]
fn covering_mid_slide_reverts_it_and_pauses_cycling() {
    let mut state = make_cycling_app_state();
    begin_automatic_slide(&mut state);

    state.apply_scene_covered(true);

    assert!(
        !state.compositor.widgets.automatic_transition_active(),
        "a slide under an opaque layer must be reverted, not run unseen"
    );
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()],
        "the layer must uncover the scene it covered"
    );
}

#[test]
fn uncovering_resumes_cycling() {
    let mut state = make_cycling_app_state();
    state.apply_scene_covered(true);

    state.apply_scene_covered(false);

    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::WaitingForTimer { .. }
    ));
}

/// Put `state` into an automatic transition already moving on screen, from `b` toward `a`.
fn move_automatic_transition(state: &mut AppState, transition: AnimatedTransition) {
    begin_automatic_slide(state);
    state.automatic_cycling.enter_transition(
        Instant::now(),
        transition,
        state.compositor.widgets.screen_width(),
    );
}

/// A destinations clock old enough that the drag-readiness ceiling has passed.
fn expired_ceiling() -> Instant {
    Instant::now()
        .checked_sub(TRANSITION_WARM_UP_TIMEOUT * 2)
        .expect("BUG: the test clock must reach two ceilings back")
}

#[test]
fn a_touch_mid_slide_lands_it_on_the_incoming_scene() {
    let mut state = make_cycling_app_state();
    move_automatic_transition(&mut state, AnimatedTransition::Slide);
    let active_scene = state.active_scene_tx.subscribe();

    assert!(state.land_automatic_transition_for_touch(Instant::now()));

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()]
    );
    assert!(
        active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state"),
        "landing the slide notifies the new active scene"
    );
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PausedDisabled { .. }
    ));
}

#[test]
fn a_touch_mid_fade_lands_it_on_the_incoming_scene() {
    let mut state = make_cycling_app_state();
    move_automatic_transition(&mut state, AnimatedTransition::Fade);

    assert!(state.land_automatic_transition_for_touch(Instant::now()));

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()]
    );
}

#[test]
fn a_touch_before_the_slide_moves_keeps_the_scene() {
    let mut state = make_cycling_app_state();
    begin_automatic_slide(&mut state);

    assert!(!state.land_automatic_transition_for_touch(Instant::now()));

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
}

/// The panel shows nothing to land, so the wake touch leaves the scene as it was.
#[test]
fn a_wake_touch_on_a_dark_screen_reverts_a_moving_slide() {
    let mut state = make_cycling_app_state();
    let screen = FakeScreenVisibility::new(false);
    state.screen_visibility = Some(Arc::clone(&screen) as Arc<dyn ScreenVisibility>);
    move_automatic_transition(&mut state, AnimatedTransition::Slide);
    let active_scene = state.active_scene_tx.subscribe();

    state.on_touch_down(&FakeTouchEvent::at_x(0, 1, 240.0));

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
    assert!(
        !active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state")
    );
}

#[test]
fn resuming_mid_slide_lets_the_slide_finish() {
    // The night-mode watch also fires when the value did not change, so a
    // daytime schedule edit re-sends `suspended: false` while cycling runs.
    // That must not cut off a slide the user is watching.
    let mut state = make_cycling_app_state();
    begin_automatic_slide(&mut state);

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: false },
    );

    assert!(
        state.compositor.widgets.automatic_transition_active(),
        "a redundant resume must leave a running slide alone"
    );
    assert!(matches!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::PreTransition { .. }
    ));
}

#[test]
fn reset_to_first_scene_lands_on_scene_zero_and_stays_paused() {
    let mut state = make_cycling_app_state();
    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: true },
    );
    state.compositor.clear_output_damage();

    handle_command(&mut state, CompositorCommand::ResetToFirstScene);

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()],
        "screen-off must reset to the first scene"
    );
    assert!(
        state.compositor.needs_redraw(),
        "the scene-0 frame must be scheduled while the panel is dark"
    );
    assert!(
        matches!(
            state.automatic_cycling.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ),
        "the reset must not re-arm cycling while still suspended"
    );
}

#[test]
fn reset_landing_mid_drag_survives_the_lift() {
    // The reset only stops tracking the drag; the gesture machine keeps its
    // accumulated dx either way, so the lift decides on its own numbers.
    let mut state = make_cycling_app_state();

    state.on_touch_down(&FakeTouchEvent::at_x(0, 1, 400.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 20, 100.0));
    assert_eq!(
        state.touch_owner,
        TouchOwner::SceneStrip,
        "a 300 px swipe on a lit panel must activate the scene drag"
    );

    handle_command(&mut state, CompositorCommand::ResetToFirstScene);
    state.on_touch_up(&FakeTouchEvent::at_x(0, 40, 100.0));

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()],
        "a lift past the commit threshold must not advance off the scene \
         the reset chose"
    );
}

/// Swipe left from x=400 to x=100 and lift: past the commit distance of a 480 px panel.
fn committing_swipe(state: &mut AppState, start_ms: u32) {
    state.on_touch_down(&FakeTouchEvent::at_x(0, start_ms, 400.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, start_ms + 20, 100.0));
    state.on_touch_up(&FakeTouchEvent::at_x(0, start_ms + 40, 100.0));
}

/// Long after any settle has landed.
fn after_the_settle() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

#[test]
fn a_committing_swipe_changes_the_scene_and_notifies_when_the_settle_lands() {
    let mut state = make_cycling_app_state();
    let active_scene = state.active_scene_tx.subscribe();

    committing_swipe(&mut state, 1);

    assert!(state.compositor.widgets.settling());
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
    assert!(
        !active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state")
    );

    assert!(!state.on_settle_tick(after_the_settle()));

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()]
    );
    assert!(
        active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state")
    );
    assert!(state.pending_lifecycle_emission);
}

#[test]
fn a_snap_back_announces_nothing() {
    let mut state = make_cycling_app_state();
    let active_scene = state.active_scene_tx.subscribe();

    state.on_touch_down(&FakeTouchEvent::at_x(0, 1, 400.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 300, 370.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 600, 360.0));
    state.on_touch_up(&FakeTouchEvent::at_x(0, 900, 360.0));

    assert!(state.compositor.widgets.settling());
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
    assert!(
        !active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state")
    );
}

#[test]
fn a_touch_cancel_mid_drag_settles_back_without_a_scene_change() {
    let mut state = make_cycling_app_state();
    let active_scene = state.active_scene_tx.subscribe();
    state.on_touch_down(&FakeTouchEvent::at_x(0, 1, 400.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 20, 100.0));

    state.on_touch_cancel();

    assert!(
        state.compositor.widgets.settling(),
        "a cancel past the commit distance settles back"
    );
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
    assert!(
        !active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state")
    );
}

#[test]
fn a_settle_keeps_the_drag_lifecycle_until_it_lands() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    let mid_slide = emit_pending_lifecycle(&mut state);

    assert!(mid_slide.is_empty(), "{mid_slide:?}");
    assert_eq!(
        state.compositor.lifecycle.last_state(&"a".to_owned()),
        Some(LifecycleState::Entering)
    );

    assert!(!state.on_settle_tick(after_the_settle()));
    let landed = emit_pending_lifecycle(&mut state);

    assert!(
        landed
            .acquires
            .contains(&("a".to_owned(), LifecycleState::Visible)),
        "{landed:?}"
    );
}

#[test]
fn the_drag_ceiling_restarts_when_the_settle_lands() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);
    let long_ago = expired_ceiling();
    state.destinations_emptied_at = Some(long_ago);

    emit_pending_lifecycle(&mut state);
    assert_eq!(state.destinations_emptied_at, Some(long_ago));

    state.on_settle_tick(after_the_settle());

    assert!(
        state
            .destinations_emptied_at
            .is_some_and(|at| at > long_ago),
        "the landing changes the scene and empties the destinations"
    );
}

#[test]
fn a_settle_tick_damages_the_output_until_the_spring_lands() {
    let mut state = make_cycling_app_state();
    let before_the_lift = Instant::now();
    committing_swipe(&mut state, 1);
    state.compositor.clear_output_damage();

    assert!(state.on_settle_tick(before_the_lift));
    assert!(state.compositor.needs_redraw());

    let landed = after_the_settle();
    assert!(!state.on_settle_tick(landed));

    assert!(!state.compositor.widgets.strip_moving());
    assert_eq!(
        state.automatic_cycling.phase(),
        AutomaticCyclingPhase::WaitingForTimer { started_at: landed },
        "cycling waits a full period from the landing"
    );
}

#[test]
fn a_lift_into_a_settle_arms_its_tick() {
    let mut state = make_cycling_app_state();
    let generation_before = state.settle_tick_generation;

    committing_swipe(&mut state, 1);

    assert!(state.compositor.widgets.settling());
    assert_ne!(
        state.settle_tick_generation, generation_before,
        "nothing else drives the settle's frames"
    );
}

#[test]
fn a_cancel_into_a_settle_arms_its_tick() {
    let mut state = make_cycling_app_state();
    state.on_touch_down(&FakeTouchEvent::at_x(0, 1, 400.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 20, 100.0));
    let generation_before = state.settle_tick_generation;

    state.on_touch_cancel();

    assert!(state.compositor.widgets.settling());
    assert_ne!(
        state.settle_tick_generation, generation_before,
        "nothing else drives the settle's frames"
    );
}

#[test]
fn a_settle_tick_after_a_landing_drops_itself_without_damage() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);
    state.compositor.widgets.land_settle();
    state.compositor.clear_output_damage();

    assert!(!state.on_settle_tick(Instant::now()));

    assert!(!state.compositor.needs_redraw());
}

#[test]
fn a_reset_to_the_first_scene_mid_settle_ends_it() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    handle_command(&mut state, CompositorCommand::ResetToFirstScene);

    assert!(!state.compositor.widgets.strip_moving());
    let emission = emit_pending_lifecycle(&mut state);
    assert!(!emission.is_empty());
    assert!(!state.pending_lifecycle_emission);
}

#[test]
fn a_new_active_scene_mid_settle_ends_it() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    handle_command(
        &mut state,
        CompositorCommand::SetActiveScene {
            layout: test_scene("b"),
        },
    );

    assert!(!state.compositor.widgets.strip_moving());
    let emission = emit_pending_lifecycle(&mut state);
    assert!(!emission.is_empty());
    assert!(!state.pending_lifecycle_emission);
}

#[test]
fn a_new_cycling_list_mid_settle_ends_it() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCycling {
            scenes: vec![test_scene("a"), test_scene("b"), test_scene("c")],
        },
    );

    assert!(!state.compositor.widgets.strip_moving());
    let emission = emit_pending_lifecycle(&mut state);
    assert!(!emission.is_empty());
    assert!(!state.pending_lifecycle_emission);
}

/// An overlay mapping or unmapping mid-glide changes which neighbours stay awake,
/// which never includes the two scenes the glide draws.
#[test]
fn a_neighbour_suppression_flip_mid_settle_keeps_the_scenes_on_show() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    state.apply_neighbors_suppressed(true, Instant::now());

    assert!(!state.pending_lifecycle_emission);
    assert_eq!(
        state.compositor.lifecycle.last_state(&"a".to_owned()),
        Some(LifecycleState::Entering)
    );
    assert_eq!(
        state.compositor.lifecycle.last_state(&"b".to_owned()),
        Some(LifecycleState::Leaving)
    );
}

#[test]
fn no_automatic_transition_starts_during_a_settle() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    state.on_scene_cycling_timer(Instant::now() + Duration::from_secs(60));

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert!(state.compositor.widgets.settling());
}

#[test]
fn a_touch_on_the_settle_lands_the_new_scene() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);
    let active_scene = state.active_scene_tx.subscribe();

    state.on_touch_down(&FakeTouchEvent::at_x(0, 60, 240.0));

    assert!(
        active_scene
            .has_changed()
            .expect("BUG: the sender lives in the state")
    );
    let emission = emit_pending_lifecycle(&mut state);

    assert!(
        emission
            .acquires
            .contains(&("a".to_owned(), LifecycleState::Visible)),
        "{emission:?}"
    );
}

#[test]
fn a_second_flick_moves_on_when_the_scene_beyond_is_ready() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    state.on_touch_down(&FakeTouchEvent::at_x(0, 60, 400.0));
    // On hardware the scene beyond still holds the buffers it drew before.
    state.destinations_emptied_at = Some(expired_ceiling());
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 80, 100.0));
    state.on_touch_up(&FakeTouchEvent::at_x(0, 100, 100.0));
    state.on_settle_tick(after_the_settle());

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
}

/// The scene beyond only starts waking when the settle lands, here at the second touch-down.
#[test]
fn a_second_flick_is_held_back_while_the_scene_beyond_has_no_buffer() {
    let mut state = make_cycling_app_state();
    committing_swipe(&mut state, 1);

    committing_swipe(&mut state, 60);

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()],
        "a swipe toward a scene still waking is refused"
    );
    assert!(!state.compositor.widgets.strip_moving());
}

/// A swipe back that starts before the landed swipe's lifecycle flushed.
/// The first drag emits inline (`a` Entering, `b` Leaving), and its settle keeps those states.
/// The touch that lands the settle defers the landing's emission to the next handled frame,
/// and the second drag reverses both widgets while that emission is pending.
#[test]
fn a_swipe_back_before_the_frame_emits_only_legal_transitions() {
    let mut state = make_cycling_app_state();

    state.on_touch_down(&FakeTouchEvent::at_x(0, 1, 400.0));
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 20, 100.0));
    assert_eq!(
        state.compositor.lifecycle.last_state(&"a".to_owned()),
        Some(LifecycleState::Entering),
        "a drag with nothing pending emits inline"
    );
    state.on_touch_up(&FakeTouchEvent::at_x(0, 40, 100.0));
    assert!(!state.pending_lifecycle_emission);

    state.on_touch_down(&FakeTouchEvent::at_x(0, 60, 100.0));
    assert!(
        state.pending_lifecycle_emission,
        "the landing must defer its emission to the next handled frame"
    );
    // On hardware the destination still holds the buffers it drew before the swipe,
    // so the warm-up ceiling does not hold the drag back.
    state.destinations_emptied_at = Some(expired_ceiling());
    state.on_touch_motion(&FakeTouchEvent::at_x(0, 80, 400.0));
    assert_eq!(
        state.touch_owner,
        TouchOwner::SceneStrip,
        "the swipe back must activate a scene drag"
    );

    let emission = emit_pending_lifecycle(&mut state);

    assert!(emission.releases.is_empty(), "{emission:?}");
    assert_eq!(
        emission.acquires,
        vec![
            ("a".to_owned(), LifecycleState::Visible),
            ("a".to_owned(), LifecycleState::Leaving),
            ("b".to_owned(), LifecycleState::Prepared),
            ("b".to_owned(), LifecycleState::Entering),
        ],
        "each widget passes through the state the swipe back skipped"
    );
}

#[test]
fn resume_re_arms_cycling_with_a_fresh_timer() {
    let mut state = make_cycling_app_state();
    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: true },
    );
    handle_command(&mut state, CompositorCommand::ResetToFirstScene);

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: false },
    );

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()],
        "leaving night mode must not move the scene"
    );
    assert!(
        matches!(
            state.automatic_cycling.phase(),
            AutomaticCyclingPhase::WaitingForTimer { .. }
        ),
        "leaving night mode must resume cycling with a fresh timer"
    );
}

#[test]
fn touch_on_dark_screen_wakes_but_is_not_delivered() {
    let screen = FakeScreenVisibility::new(false);
    let mut state = make_app_state_with_screen(&screen);
    let mut event_rx = state.event_tx.subscribe();

    state.handle_input_event(touch_down(0, 1));

    assert_eq!(
        compositor_events(&mut event_rx),
        [CompositorEvent::TouchSequenceStarted],
        "the consumed touch must still wake the screen"
    );
    assert!(
        state.gesture_slot.is_none(),
        "a dark-screen touch must not enter gesture arbitration"
    );
    assert!(
        !state.touch_frame_dirty,
        "a dark-screen touch must not emit wl_touch events"
    );
    assert!(
        !state.active_touch_slots.is_empty(),
        "the consumed slot still counts toward the touch sequence"
    );

    state.handle_input_event(touch_up(0, 2));
    assert!(state.active_touch_slots.is_empty());

    screen.set_visible(true);
    state.handle_input_event(touch_down(0, 3));
    assert!(
        state.gesture_slot.is_some(),
        "a touch after wake must be delivered normally"
    );
}

fn compositor_events(
    event_rx: &mut tokio::sync::broadcast::Receiver<CompositorEvent>,
) -> Vec<CompositorEvent> {
    std::iter::from_fn(|| event_rx.try_recv().ok()).collect()
}

fn touch_down(slot: u32, time_msec: u32) -> InputEvent<FakeBackend> {
    InputEvent::TouchDown {
        event: FakeTouchEvent::new(slot, time_msec),
    }
}

fn touch_up(slot: u32, time_msec: u32) -> InputEvent<FakeBackend> {
    InputEvent::TouchUp {
        event: FakeTouchEvent::new(slot, time_msec),
    }
}

fn touch_cancel(slot: u32, time_msec: u32) -> InputEvent<FakeBackend> {
    InputEvent::TouchCancel {
        event: FakeTouchEvent::new(slot, time_msec),
    }
}

#[test]
fn a_touch_sequence_is_reported_once_at_each_end() {
    let mut state = make_app_state();
    let mut event_rx = state.event_tx.subscribe();

    state.handle_input_event(touch_down(0, 1));
    assert_eq!(
        compositor_events(&mut event_rx),
        [CompositorEvent::TouchSequenceStarted]
    );

    state.handle_input_event(touch_down(1, 2));
    state.handle_input_event(touch_up(0, 3));
    assert!(
        compositor_events(&mut event_rx).is_empty(),
        "the panel stayed touched while a second finger came and the first left"
    );

    state.handle_input_event(touch_up(1, 4));
    assert_eq!(
        compositor_events(&mut event_rx),
        [CompositorEvent::TouchSequenceEnded]
    );
}

#[test]
fn a_cancelled_touch_sequence_is_reported_over() {
    let mut state = make_app_state();
    let mut event_rx = state.event_tx.subscribe();
    state.handle_input_event(touch_down(0, 1));

    state.handle_input_event(touch_cancel(0, 2));

    assert_eq!(
        compositor_events(&mut event_rx),
        [
            CompositorEvent::TouchSequenceStarted,
            CompositorEvent::TouchSequenceEnded
        ]
    );
}

#[test]
fn a_removed_touch_device_ends_the_touch_sequence() {
    let mut state = make_app_state();
    let mut event_rx = state.event_tx.subscribe();
    state.handle_input_event(touch_down(0, 1));

    state.handle_input_event(InputEvent::<FakeBackend>::DeviceRemoved {
        device: FakeTouchscreen,
    });

    assert_eq!(
        compositor_events(&mut event_rx),
        [
            CompositorEvent::TouchSequenceStarted,
            CompositorEvent::TouchSequenceEnded
        ],
        "a controller dropping mid-touch must not leave the hold standing until the cap"
    );
}

#[test]
fn touch_guard_follows_the_panel_not_the_command_queue() {
    // Both directions of the race a mirrored screen-power flag lost: the
    // hardware transition happens first, any command about it arrives
    // later, and touches in between must follow the panel.
    let screen = FakeScreenVisibility::new(true);
    let mut state = make_app_state_with_screen(&screen);

    screen.set_visible(false);
    state.on_touch_down(&FakeTouchEvent::new(0, 1));
    assert!(
        state.gesture_slot.is_none(),
        "a touch after power-off must be consumed before the command lands"
    );
    state.on_touch_up(&FakeTouchEvent::new(0, 2));

    screen.set_visible(true);
    state.on_touch_down(&FakeTouchEvent::new(0, 3));
    assert!(
        state.gesture_slot.is_some(),
        "a touch on a lit panel must be delivered before the command lands"
    );
}

#[test]
fn unreadable_backlight_delivers_touches() {
    let screen = FakeScreenVisibility::new(false);
    let mut state = make_app_state_with_screen(&screen);
    screen.fail_reads();

    state.on_touch_down(&FakeTouchEvent::new(0, 1));

    assert!(
        state.gesture_slot.is_some(),
        "an unreadable backlight must fail open, never swallow every touch"
    );
}

#[test]
fn alarm_dismiss_wins_over_dark_screen_touch_inhibit() {
    let screen = FakeScreenVisibility::new(false);
    let mut state = make_app_state_with_screen(&screen);
    state.compositor.alarm.ring("07:30", "", "", false);

    state.on_touch_down(&FakeTouchEvent::new(0, 1));

    assert!(
        !state.compositor.alarm.is_ringing(),
        "a touch on a dark ringing screen must still dismiss the alarm"
    );
}

#[test]
fn resume_does_not_override_disabled_cycling_config() {
    let mut state = make_app_state();
    state.automatic_cycling.set_config(cycling_config(false));
    state
        .compositor
        .widgets
        .set_scene_cycling(vec![test_scene("a"), test_scene("b")]);

    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: true },
    );
    handle_command(
        &mut state,
        CompositorCommand::SetSceneCyclingSuspended { suspended: false },
    );

    assert!(
        matches!(
            state.automatic_cycling.phase(),
            AutomaticCyclingPhase::PausedDisabled { .. }
        ),
        "resuming lifts only the suspend gate, never the user's disabled config"
    );
}

/// What a widget's `wl_touch` receives when libinput drives the compositor.
///
/// smithay's delivery depends on where frames fall,
/// so these tests feed whole libinput batches and read the events off a real client.
mod touch_delivery;
