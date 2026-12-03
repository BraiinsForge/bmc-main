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
    AnimatedTransition, AppState, FakeBackend, FakeTouchEvent, FakeTouchscreen, Landing,
    TouchOwner, after_the_settle, expired_ceiling, make_cycling_app_state,
    move_automatic_transition,
};
use crate::compositor::screen_edge::{EdgeFlags, ScreenEdgeSession, ScreenEdgeUserData};
use crate::compositor::state::create_test_shm_buffer;
use crate::compositor::state::{ClientState, CompositorState};
use deck_screen_edge_v1::server::{
    deck_auto_hide_screen_edge_v1::DeckAutoHideScreenEdgeV1, deck_screen_edge_manager_v1::Border,
};
use smithay::backend::input::InputEvent;
use smithay::reexports::wayland_server::{
    Client, protocol::wl_surface::WlSurface as ServerSurface,
};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    wl_touch,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy as _, QueueHandle};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Received {
    Down,
    Motion,
    Up,
    Frame,
    Cancel,
}

#[derive(Default)]
struct TouchClient {
    compositor: Option<wl_compositor::WlCompositor>,
    seat: Option<wl_seat::WlSeat>,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    configured_size: Option<(u32, u32)>,
    received: Vec<Received>,
    synced: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for TouchClient {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(6), qh, ()));
                }
                "wl_seat" => {
                    state.seat = Some(registry.bind(name, version.min(7), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "zwlr_layer_shell_v1" => {
                    state.layer_shell = Some(registry.bind(name, version.min(4), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: wl_compositor::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm::WlShm, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for TouchClient {
    fn event(
        _: &mut Self,
        _: &zwlr_layer_shell_v1::ZwlrLayerShellV1,
        _: zwlr_layer_shell_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for TouchClient {
    fn event(
        state: &mut Self,
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            layer_surface.ack_configure(serial);
            state.configured_size = Some((width, height));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for TouchClient {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.synced = true;
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for TouchClient {
    fn event(
        state: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "shape and orientation say nothing about the touch sequence's lifecycle"
        )]
        let received = match event {
            wl_touch::Event::Down { .. } => Received::Down,
            wl_touch::Event::Motion { .. } => Received::Motion,
            wl_touch::Event::Up { .. } => Received::Up,
            wl_touch::Event::Frame => Received::Frame,
            wl_touch::Event::Cancel => Received::Cancel,
            _ => return,
        };
        state.received.push(received);
    }
}

struct Connected {
    conn: Connection,
    queue: EventQueue<TouchClient>,
    client: TouchClient,
    server_client: Client,
    client_surface: wl_surface::WlSurface,
    surface: ServerSurface,
}

impl Connected {
    fn received(&mut self, state: &mut AppState) -> Vec<Received> {
        sync(state, &self.conn, &mut self.queue, &mut self.client);
        std::mem::take(&mut self.client.received)
    }
}

/// Let the server handle the client's requests,
/// then read every event it sent before its `wl_display.sync` reply.
fn sync(
    state: &mut AppState,
    conn: &Connection,
    queue: &mut EventQueue<TouchClient>,
    client: &mut TouchClient,
) {
    client.synced = false;
    conn.display().sync(&queue.handle(), ());
    conn.flush()
        .expect("BUG: test client flush should succeed on a live socket pair");
    state
        .display
        .dispatch_clients(&mut state.compositor)
        .expect("BUG: test server dispatch should succeed on a live socket pair");
    state
        .display
        .flush_clients()
        .expect("BUG: test server flush should succeed on a live socket pair");
    while !client.synced {
        queue
            .blocking_dispatch(client)
            .expect("BUG: the sync reply must reach the test client");
    }
}

fn connect(state: &mut AppState) -> Connected {
    let (server_stream, client_stream) =
        UnixStream::pair().expect("BUG: test Wayland socket pair should initialize");
    let server_client = state
        .display
        .handle()
        .insert_client(server_stream, Arc::new(ClientState::default()))
        .expect("BUG: test Wayland client should register");
    let conn = Connection::from_socket(client_stream)
        .expect("BUG: test client socket should form a Wayland connection");
    let mut queue = conn.new_event_queue();
    let mut client = TouchClient::default();
    conn.display().get_registry(&queue.handle(), ());
    sync(state, &conn, &mut queue, &mut client);

    let qh = queue.handle();
    let client_surface = client
        .compositor
        .as_ref()
        .expect("BUG: the compositor must advertise wl_compositor")
        .create_surface(&qh, ());
    client
        .seat
        .as_ref()
        .expect("BUG: the compositor must advertise wl_seat")
        .get_touch(&qh, ());
    sync(state, &conn, &mut queue, &mut client);

    let surface = server_client
        .object_from_protocol_id::<ServerSurface>(
            &state.display.handle(),
            client_surface.id().protocol_id(),
        )
        .expect("BUG: the server must hold the surface the client created");
    Connected {
        conn,
        queue,
        client,
        server_client,
        client_surface,
        surface,
    }
}

/// The widget filling the active scene of `make_cycling_app_state`.
fn connect_widget(state: &mut AppState) -> Connected {
    let widget = connect(state);
    let active = state.compositor.widgets.active_visible_widget_ids();
    let [instance_id] = active.as_slice() else {
        panic!("BUG: the cycling fixture shows one widget, got {active:?}");
    };
    state
        .compositor
        .render_surfaces
        .insert(instance_id.clone(), widget.surface.clone());
    widget
}

/// Arm a top-edge reveal owned by another client's surface.
///
/// The owner's connection is returned only to keep its socket open.
/// It is never read, as it has no proxy for the edge object the server made.
fn arm_top_edge(state: &mut AppState) -> Connected {
    let tray = connect(state);
    let edge = tray
        .server_client
        .create_resource::<DeckAutoHideScreenEdgeV1, _, CompositorState>(
            &state.display.handle(),
            1,
            ScreenEdgeUserData {
                surface: tray.surface.clone(),
            },
        )
        .expect("BUG: test screen-edge resource must be created");
    state
        .compositor
        .screen_edge_sessions
        .push(ScreenEdgeSession {
            resource: edge,
            surface: tray.surface.clone(),
            flags: EdgeFlags {
                border: Border::Top,
                armed: true,
                revealed: false,
            },
        });
    tray
}

/// Map a layer surface over the top `OVERLAY_HEIGHT` px of the panel, as a ringing alarm does.
fn connect_overlay(state: &mut AppState) -> Connected {
    let mut overlay = connect(state);
    let qh = overlay.queue.handle();
    let layer_surface = overlay
        .client
        .layer_shell
        .as_ref()
        .expect("BUG: the compositor must advertise zwlr_layer_shell_v1")
        .get_layer_surface(
            &overlay.client_surface,
            None,
            zwlr_layer_shell_v1::Layer::Overlay,
            "overlay".to_owned(),
            &qh,
            (),
        );
    layer_surface.set_anchor(
        zwlr_layer_surface_v1::Anchor::Top
            | zwlr_layer_surface_v1::Anchor::Left
            | zwlr_layer_surface_v1::Anchor::Right,
    );
    layer_surface.set_size(0, OVERLAY_HEIGHT);
    overlay.client_surface.commit();
    sync(
        state,
        &overlay.conn,
        &mut overlay.queue,
        &mut overlay.client,
    );

    let (width, height) = overlay
        .client
        .configured_size
        .expect("BUG: the first commit must configure the layer surface");
    let shm = overlay
        .client
        .shm
        .as_ref()
        .expect("BUG: the compositor must advertise wl_shm");
    let buffer = create_test_shm_buffer(shm, &qh, width, height);
    overlay.client_surface.attach(Some(&buffer), 0, 0);
    overlay.client_surface.commit();
    sync(
        state,
        &overlay.conn,
        &mut overlay.queue,
        &mut overlay.client,
    );
    overlay
}

const OVERLAY_HEIGHT: u32 = 200;

fn down(time_msec: u32, x: f64, y: f64) -> InputEvent<FakeBackend> {
    InputEvent::TouchDown {
        event: FakeTouchEvent::at(0, time_msec, x, y),
    }
}

fn motion(time_msec: u32, x: f64, y: f64) -> InputEvent<FakeBackend> {
    InputEvent::TouchMotion {
        event: FakeTouchEvent::at(0, time_msec, x, y),
    }
}

fn up(time_msec: u32) -> InputEvent<FakeBackend> {
    InputEvent::TouchUp {
        event: FakeTouchEvent::new(0, time_msec),
    }
}

fn cancel(time_msec: u32) -> InputEvent<FakeBackend> {
    InputEvent::TouchCancel {
        event: FakeTouchEvent::new(0, time_msec),
    }
}

/// Feed one libinput batch: `events`, then the `TouchFrame` closing it.
fn batch<const N: usize>(state: &mut AppState, events: [InputEvent<FakeBackend>; N]) {
    for event in events {
        state.handle_input_event(event);
    }
    state.handle_input_event(InputEvent::<FakeBackend>::TouchFrame {
        event: FakeTouchEvent::new(0, 0),
    });
}

#[test]
fn a_scene_swipe_cancels_the_widget_touch() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);

    batch(&mut state, [down(1, 400.0, 600.0)]);
    batch(&mut state, [motion(10, 395.0, 600.0)]);
    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Frame
        ],
        "a move inside the dead zone belongs to the widget"
    );

    batch(&mut state, [motion(20, 100.0, 600.0)]);
    assert_eq!(
        state.touch_owner,
        TouchOwner::SceneStrip,
        "a 300 px swipe must start a scene drag"
    );
    assert_eq!(
        widget.received(&mut state),
        [Received::Motion, Received::Cancel],
        "the swipe must cancel the widget's touch in the batch that started it"
    );

    batch(&mut state, [motion(30, 80.0, 600.0)]);
    batch(&mut state, [up(40)]);
    assert_eq!(
        widget.received(&mut state),
        [],
        "the swipe owns the rest of the sequence, the lift included"
    );
}

/// Connect scene `a`'s widget, then move an automatic slide from `b` toward it.
fn sliding_onto_a_connected_widget(state: &mut AppState) -> Connected {
    let widget = connect(state);
    state
        .compositor
        .render_surfaces
        .insert("a".to_owned(), widget.surface.clone());
    move_automatic_transition(state, AnimatedTransition::Slide);
    widget
}

#[test]
fn a_touch_during_the_automatic_slide_lands_it_and_reaches_no_widget() {
    let mut state = make_cycling_app_state();
    let mut widget = sliding_onto_a_connected_widget(&mut state);

    batch(&mut state, [down(60, 240.0, 600.0)]);
    batch(&mut state, [motion(70, 245.0, 600.0)]);
    batch(&mut state, [up(80)]);

    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()]
    );
    assert_eq!(
        widget.received(&mut state),
        [],
        "the slide may have carried the widget under the finger"
    );
}

#[test]
fn a_touch_that_landed_the_slide_swipes_on_without_a_widget_cancel() {
    let mut state = make_cycling_app_state();
    let mut widget = sliding_onto_a_connected_widget(&mut state);

    batch(&mut state, [down(60, 400.0, 600.0)]);
    state.destinations_emptied_at = Some(expired_ceiling());
    batch(&mut state, [motion(80, 100.0, 600.0)]);
    assert_eq!(state.touch_owner, TouchOwner::SceneStrip);
    batch(&mut state, [up(100)]);
    state.on_settle_tick(after_the_settle());

    assert_eq!(widget.received(&mut state), []);
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
}

#[test]
fn a_touch_that_landed_the_slide_cannot_reveal_an_edge() {
    let mut state = make_cycling_app_state();
    let _widget = sliding_onto_a_connected_widget(&mut state);
    let _tray = arm_top_edge(&mut state);

    batch(&mut state, [down(60, 240.0, 100.0)]);
    batch(&mut state, [motion(80, 240.0, 200.0)]);

    assert_eq!(state.touch_owner, TouchOwner::Nobody(Landing::LandedMotion));
}

#[test]
fn an_overlay_that_appeared_during_the_slide_still_takes_the_touch() {
    let mut state = make_cycling_app_state();
    let mut widget = sliding_onto_a_connected_widget(&mut state);
    let mut overlay = connect_overlay(&mut state);

    batch(&mut state, [down(60, 240.0, 100.0)]);

    assert!(!state.compositor.widgets.automatic_transition_active());
    assert_eq!(
        overlay.received(&mut state),
        [Received::Down, Received::Frame]
    );
    assert_eq!(widget.received(&mut state), []);
}

#[test]
fn the_next_touch_reaches_the_widget_again() {
    let mut state = make_cycling_app_state();
    let mut widget = sliding_onto_a_connected_widget(&mut state);
    batch(&mut state, [down(60, 240.0, 600.0)]);
    batch(&mut state, [up(80)]);

    batch(&mut state, [down(100, 240.0, 600.0)]);

    assert_eq!(
        widget.received(&mut state),
        [Received::Down, Received::Frame]
    );
}

/// Swipe from scene `b` toward `a` past the commit distance, then connect `a`'s widget while the settle runs.
fn settling_onto_a_connected_widget(state: &mut AppState) -> Connected {
    batch(state, [down(1, 400.0, 600.0)]);
    batch(state, [motion(20, 100.0, 600.0)]);
    batch(state, [up(40)]);
    assert!(state.compositor.widgets.settling());
    let widget = connect(state);
    state
        .compositor
        .render_surfaces
        .insert("a".to_owned(), widget.surface.clone());
    widget
}

#[test]
fn a_touch_during_the_settle_lands_it_and_reaches_no_widget() {
    let mut state = make_cycling_app_state();
    let mut widget = settling_onto_a_connected_widget(&mut state);
    state.compositor.clear_output_damage();

    batch(&mut state, [down(60, 240.0, 600.0)]);

    assert!(!state.compositor.widgets.strip_moving());
    assert!(state.compositor.needs_redraw());

    batch(&mut state, [motion(70, 245.0, 600.0)]);
    batch(&mut state, [up(80)]);
    assert_eq!(
        widget.received(&mut state),
        [],
        "the settle may have carried the widget under the finger"
    );
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["a".to_owned()],
        "the touch that landed the settle does not swipe"
    );
}

#[test]
fn a_touch_that_landed_the_settle_swipes_on_without_a_widget_cancel() {
    let mut state = make_cycling_app_state();
    let mut widget = settling_onto_a_connected_widget(&mut state);

    batch(&mut state, [down(60, 400.0, 600.0)]);
    state.destinations_emptied_at = Some(expired_ceiling());
    batch(&mut state, [motion(80, 100.0, 600.0)]);
    assert_eq!(state.touch_owner, TouchOwner::SceneStrip);
    batch(&mut state, [up(100)]);
    state.on_settle_tick(after_the_settle());

    assert_eq!(widget.received(&mut state), []);
    assert_eq!(
        state.compositor.widgets.active_visible_widget_ids(),
        vec!["b".to_owned()]
    );
}

#[test]
fn a_libinput_cancel_after_a_scene_swipe_does_not_cancel_the_widget_again() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);

    batch(&mut state, [down(1, 400.0, 600.0)]);
    batch(&mut state, [motion(10, 100.0, 600.0)]);
    assert_eq!(
        state.touch_owner,
        TouchOwner::SceneStrip,
        "a 300 px swipe must start a scene drag"
    );
    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Cancel
        ],
        "the swipe must cancel the widget's touch once"
    );

    batch(&mut state, [cancel(20)]);
    assert_eq!(
        widget.received(&mut state),
        [],
        "a libinput cancel after the swipe must not cancel the widget again"
    );
}

#[test]
fn a_top_edge_reveal_cancels_the_widget_touch() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);
    let _tray = arm_top_edge(&mut state);

    batch(&mut state, [down(1, 240.0, 100.0)]);
    batch(&mut state, [motion(10, 240.0, 110.0)]);
    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Frame
        ],
        "a move short of the reveal threshold belongs to the widget"
    );

    batch(&mut state, [motion(20, 240.0, 200.0)]);
    assert_eq!(
        state.touch_owner,
        TouchOwner::ScreenEdge,
        "a 100 px pull from the top must reveal it"
    );
    assert_eq!(
        widget.received(&mut state),
        [Received::Motion, Received::Cancel],
        "the reveal must cancel the widget's touch in the batch that started it"
    );

    batch(&mut state, [cancel(30)]);
    assert_eq!(
        widget.received(&mut state),
        [],
        "a libinput cancel after the reveal must not cancel the widget again"
    );
}

#[test]
fn a_libinput_cancel_reaches_the_widget_once() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);

    batch(&mut state, [down(1, 400.0, 600.0)]);
    batch(&mut state, [motion(10, 395.0, 600.0)]);
    batch(&mut state, [cancel(20)]);

    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Frame,
            Received::Motion,
            Received::Cancel
        ],
        "a libinput cancel must reach the widget behind a motion to where it last saw the touch"
    );
}

#[test]
fn a_finger_landing_on_an_overlay_takes_its_touch_over_from_the_last() {
    let mut state = make_cycling_app_state();
    let mut overlay = connect_overlay(&mut state);
    let second_finger = 1;

    batch(&mut state, [down(1, 240.0, 100.0)]);
    batch(
        &mut state,
        [InputEvent::TouchDown {
            event: FakeTouchEvent::at(second_finger, 5, 300.0, 100.0),
        }],
    );
    batch(&mut state, [up(10)]);
    batch(
        &mut state,
        [InputEvent::TouchUp {
            event: FakeTouchEvent::new(second_finger, 20),
        }],
    );

    assert_eq!(
        overlay.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Up,
            Received::Down,
            Received::Frame,
            Received::Up,
            Received::Frame
        ],
        "rolled typing lifts the last key as the next lands, and the last finger's own lift adds nothing"
    );
}

#[test]
fn a_finger_landing_on_an_overlay_after_the_newer_one_lifted_still_reaches_it() {
    let mut state = make_cycling_app_state();
    let mut overlay = connect_overlay(&mut state);
    let newer = 1;
    batch(&mut state, [down(1, 240.0, 100.0)]);
    batch(
        &mut state,
        [InputEvent::TouchDown {
            event: FakeTouchEvent::at(newer, 5, 300.0, 100.0),
        }],
    );
    batch(
        &mut state,
        [InputEvent::TouchUp {
            event: FakeTouchEvent::new(newer, 10),
        }],
    );
    overlay.received(&mut state);

    batch(
        &mut state,
        [InputEvent::TouchDown {
            event: FakeTouchEvent::at(newer, 15, 300.0, 100.0),
        }],
    );

    assert_eq!(
        overlay.received(&mut state),
        [Received::Down, Received::Frame],
        "the first finger still resting on the glass holds no touch, so it must not block the next key"
    );
}

#[test]
fn a_finger_landing_on_an_overlay_leaves_a_widgets_held_touch_alone() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);
    batch(&mut state, [down(1, 400.0, 600.0)]);
    widget.received(&mut state);
    let mut overlay = connect_overlay(&mut state);

    batch(
        &mut state,
        [InputEvent::TouchDown {
            event: FakeTouchEvent::at(1, 5, 300.0, 100.0),
        }],
    );

    assert_eq!(
        (widget.received(&mut state), overlay.received(&mut state)),
        (vec![], vec![]),
        "lifting the widget's touch would turn its hold into a tap"
    );
}

#[test]
fn a_finger_landing_on_an_overlay_during_a_scene_drag_is_still_ignored() {
    let mut state = make_cycling_app_state();
    let mut overlay = connect_overlay(&mut state);

    batch(&mut state, [down(1, 240.0, 100.0)]);
    let landed = overlay.received(&mut state);
    state.touch_owner = TouchOwner::SceneStrip;
    batch(
        &mut state,
        [InputEvent::TouchDown {
            event: FakeTouchEvent::at(1, 5, 300.0, 100.0),
        }],
    );

    assert_eq!(
        (landed, overlay.received(&mut state)),
        (vec![Received::Down, Received::Frame], vec![]),
        "a second finger must not end a swipe in progress"
    );
}

#[test]
fn a_two_finger_libinput_cancel_reaches_the_widget_once() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);
    let second_finger = 1;

    batch(&mut state, [down(1, 400.0, 600.0)]);
    batch(
        &mut state,
        [InputEvent::TouchDown {
            event: FakeTouchEvent::at(second_finger, 5, 200.0, 600.0),
        }],
    );
    batch(
        &mut state,
        [
            cancel(20),
            InputEvent::TouchCancel {
                event: FakeTouchEvent::new(second_finger, 20),
            },
        ],
    );

    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Cancel
        ],
        "the widget had only the first finger, so cancelling both must reach it once"
    );
}

#[test]
fn a_removed_touch_device_cancels_the_widget_touch() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);

    batch(&mut state, [down(1, 400.0, 600.0)]);
    batch(&mut state, [motion(10, 395.0, 600.0)]);
    state.handle_input_event(InputEvent::<FakeBackend>::DeviceRemoved {
        device: FakeTouchscreen,
    });

    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Frame,
            Received::Motion,
            Received::Cancel
        ],
        "a touch device going away mid-touch must cancel the widget's touch with no frame to follow"
    );
}

#[test]
fn a_lift_reaches_the_widget_once() {
    let mut state = make_cycling_app_state();
    let mut widget = connect_widget(&mut state);

    batch(&mut state, [down(1, 400.0, 600.0)]);
    batch(&mut state, [motion(10, 395.0, 600.0)]);
    batch(&mut state, [up(20)]);

    assert_eq!(
        widget.received(&mut state),
        [
            Received::Down,
            Received::Frame,
            Received::Motion,
            Received::Frame,
            Received::Up,
            Received::Frame
        ],
        "a lift must end the widget's touch with an up and its frame"
    );
}
