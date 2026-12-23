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

//! Drives a real in-process Wayland client/server pair,
//! so every message is checked as the overlay sends and sees it.

use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use ::deck_scene_management_v1::client::deck_scene_layout_v1::DeckSceneLayoutV1;
use ::deck_scene_management_v1::client::deck_scene_management_v1 as client_api;
use ::deck_scene_management_v1::client::deck_scene_management_v1::Size as WireSize;
use bmc::compositor::{
    InstalledWidgetItem, SceneListItem, SceneListWidget, SceneManagementCommand, SceneOutcome,
    WidgetSize,
};
use bmc_platform::{HardwareProfile, Product};
use smithay::reexports::wayland_server::Display;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::{wl_callback, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

use crate::compositor::state::{ClientState, CompositorState};

#[derive(Default)]
struct TestClient {
    scenes: Option<client_api::DeckSceneManagementV1>,
    /// Whether the registry offered the global at all.
    offered: bool,
    /// One line per event, in arrival order.
    heard: Vec<String>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for TestClient {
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
            && interface == "deck_scene_management_v1"
        {
            state.offered = true;
            state.scenes = Some(registry.bind(name, version.min(1), qh, ()));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for TestClient {
    fn event(
        _: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<DeckSceneLayoutV1, ()> for TestClient {
    fn event(
        _: &mut Self,
        _: &DeckSceneLayoutV1,
        _: <DeckSceneLayoutV1 as wayland_client::Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<client_api::DeckSceneManagementV1, ()> for TestClient {
    fn event(
        state: &mut Self,
        _: &client_api::DeckSceneManagementV1,
        event: client_api::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use client_api::Event;
        state.heard.push(match event {
            Event::SlotGrid { columns, rows } => format!("slot_grid {columns}x{rows}"),
            Event::ScenesBegin => "scenes_begin".to_owned(),
            Event::Scene {
                scene_id,
                revision,
                enabled,
                current,
            } => format!("scene {scene_id} r{revision} on={enabled} current={current}"),
            Event::SceneWidget {
                widget_id,
                widget_type,
                name,
                size,
                row,
                col,
            } => {
                let size = size
                    .into_result()
                    .expect("BUG: the compositor sends a known size");
                format!("scene_widget {widget_id} {widget_type} {name} {size:?} at {row},{col}")
            }
            Event::InstalledWidgetsBegin => "installed_widgets_begin".to_owned(),
            Event::InstalledWidget {
                widget_type,
                name,
                sizes,
            } => format!("installed_widget {widget_type} {name} sizes={sizes:#b}"),
            Event::InstalledWidgetsDone { widget_room } => {
                format!("installed_widgets_done room={widget_room}")
            }
            Event::ScenesDone => "scenes_done".to_owned(),
            Event::SceneResult {
                serial,
                outcome,
                scene_id,
            } => {
                let outcome = outcome
                    .into_result()
                    .expect("BUG: the compositor sends a known outcome");
                format!("scene_result {serial} {outcome:?} {scene_id:?}")
            }
            other => panic!("BUG: unexpected deck_scene_management_v1 event {other:?}"),
        });
    }
}

/// An overlay's end of a real socket pair.
struct Overlay {
    conn: Connection,
    queue: EventQueue<TestClient>,
    client: TestClient,
}

impl Overlay {
    fn scenes(&self) -> &client_api::DeckSceneManagementV1 {
        self.client
            .scenes
            .as_ref()
            .expect("BUG: the compositor offers scene management")
    }

    /// Reads only what the server already sent,
    /// so an emit that sends nothing fails the test rather than hanging it.
    fn read_events(&mut self) {
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => panic!("BUG: test client read failed: {error}"),
            }
        }
        self.queue
            .dispatch_pending(&mut self.client)
            .expect("BUG: test client dispatch should succeed on what it has read");
    }
}

/// The compositor's end, with one overlay connected.
struct Server {
    display: Display<CompositorState>,
    compositor: CompositorState,
}

impl Server {
    fn deck() -> (Self, Overlay) {
        let (mut server, mut overlay) = Self::new(Product::Bmc100);
        server.send_events();
        overlay.read_events();
        overlay.client.heard.clear();
        (server, overlay)
    }

    fn new(product: Product) -> (Self, Overlay) {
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
            &HardwareProfile::for_product(product),
        );
        let mut server = Self {
            display,
            compositor,
        };
        let overlay = server.connect();
        (server, overlay)
    }

    fn connect(&mut self) -> Overlay {
        let (server_stream, client_stream) =
            UnixStream::pair().expect("BUG: unix socket pair should be creatable");
        self.display
            .handle()
            .insert_client(server_stream, Arc::new(ClientState::default()))
            .expect("BUG: test client stream should be insertable into the display");
        let conn = Connection::from_socket(client_stream)
            .expect("BUG: test client socket should form a valid connection");
        let mut queue: EventQueue<TestClient> = conn.new_event_queue();
        let qh = queue.handle();
        let mut client = TestClient::default();

        conn.display().get_registry(&qh, ());
        // The registry's globals, then the bind, each closed by a sync's `done`.
        for _ in 0..2 {
            conn.display().sync(&qh, ());
            self.take_requests(&conn);
            self.send_events();
            queue
                .blocking_dispatch(&mut client)
                .expect("BUG: test client dispatch should succeed once the server has replied");
        }
        Overlay {
            conn,
            queue,
            client,
        }
    }

    fn take_requests(&mut self, conn: &Connection) {
        conn.flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        self.display
            .dispatch_clients(&mut self.compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
    }

    fn send_events(&mut self) {
        self.display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
    }
}

#[test]
fn a_scene_is_listed_with_its_widgets_in_order() {
    let (mut server, mut overlay) = Server::deck();
    server
        .compositor
        .scene_management
        .set_scenes(vec![SceneListItem {
            id: "s1".to_owned(),
            widgets: vec![
                SceneListWidget {
                    id: "w1".to_owned(),
                    widget_type: "clock".to_owned(),
                    name: "Clock".to_owned(),
                    size: WidgetSize::Large,
                    row: 0,
                    col: 0,
                },
                SceneListWidget {
                    id: "w2".to_owned(),
                    widget_type: "weather".to_owned(),
                    name: "Weather".to_owned(),
                    size: WidgetSize::Small,
                    row: 1,
                    col: 3,
                },
            ],
            revision: 9,
            enabled: true,
            current: true,
        }]);
    server.send_events();
    overlay.read_events();

    assert_eq!(
        overlay.client.heard,
        [
            "scenes_begin",
            "scene s1 r9 on=1 current=1",
            "scene_widget w1 clock Clock Large at 0,0",
            "scene_widget w2 weather Weather Small at 1,3",
            "scenes_done",
        ]
    );
}

#[test]
fn a_refused_switch_is_answered_under_its_serial() {
    let (mut server, mut overlay) = Server::deck();
    overlay.scenes().set_scene_enabled(7, "s1".to_owned(), 0);
    server.take_requests(&overlay.conn);
    let commands = server.compositor.scene_management.drain_commands();
    let [SceneManagementCommand::SetEnabled { ticket, .. }] = commands.as_slice() else {
        panic!("a set_scene_enabled must queue one command, got {commands:?}");
    };

    server
        .compositor
        .scene_management
        .scene_result(*ticket, SceneOutcome::Busy, None);
    server.send_events();
    overlay.read_events();

    assert_eq!(overlay.client.heard, ["scene_result 7 Busy None"]);
}

#[test]
fn an_installed_widget_lists_its_sizes_as_bits() {
    let (mut server, mut overlay) = Server::deck();
    server.compositor.scene_management.set_installed_widgets(
        vec![InstalledWidgetItem {
            widget_type: "clock".to_owned(),
            name: "Clock".to_owned(),
            sizes: vec![WidgetSize::Small, WidgetSize::Full],
        }],
        3,
    );
    server.send_events();
    overlay.read_events();

    assert_eq!(
        overlay.client.heard,
        [
            "installed_widgets_begin",
            "installed_widget clock Clock sizes=0b1001",
            "installed_widgets_done room=3",
        ]
    );
}

#[test]
fn a_save_carries_its_layout_and_revision() {
    let (mut server, overlay) = Server::deck();
    let qh = overlay.queue.handle();
    let scenes = overlay.scenes();
    let layout = scenes.create_layout(&qh, ());
    layout.add_widget(
        Some("w1".to_owned()),
        "clock".to_owned(),
        WireSize::Medium,
        1,
        2,
    );
    layout.add_widget(None, "weather".to_owned(), WireSize::Small, 0, 0);
    scenes.save_scene(3, Some("s1".to_owned()), 9, &layout);
    layout.destroy();
    server.take_requests(&overlay.conn);

    let commands = server.compositor.scene_management.drain_commands();
    let [
        SceneManagementCommand::Save {
            scene_id,
            revision,
            widgets,
            ..
        },
    ] = commands.as_slice()
    else {
        panic!("a save must queue one command, got {commands:?}");
    };
    let sent: Vec<_> = widgets
        .iter()
        .map(|widget| {
            (
                widget.id.as_deref(),
                widget.widget_type.as_str(),
                widget.size,
            )
        })
        .collect();
    assert_eq!(
        (scene_id.as_deref(), *revision, sent),
        (
            Some("s1"),
            9,
            vec![
                (Some("w1"), "clock", WidgetSize::Medium),
                (None, "weather", WidgetSize::Small)
            ]
        )
    );
}

#[test]
fn a_save_names_the_scene_it_saved() {
    let (mut server, mut overlay) = Server::deck();
    let qh = overlay.queue.handle();
    let scenes = overlay.scenes();
    let layout = scenes.create_layout(&qh, ());
    scenes.save_scene(3, None, 0, &layout);
    server.take_requests(&overlay.conn);
    let commands = server.compositor.scene_management.drain_commands();
    let [SceneManagementCommand::Save { ticket, .. }] = commands.as_slice() else {
        panic!("a save must queue one command, got {commands:?}");
    };

    server.compositor.scene_management.scene_result(
        *ticket,
        SceneOutcome::Ok,
        Some("new".to_owned()),
    );
    server.send_events();
    overlay.read_events();

    assert_eq!(overlay.client.heard, ["scene_result 3 Ok Some(\"new\")"]);
}

#[test]
fn a_conflict_is_answered_under_its_serial() {
    let (mut server, mut overlay) = Server::deck();
    let qh = overlay.queue.handle();
    let scenes = overlay.scenes();
    let layout = scenes.create_layout(&qh, ());
    scenes.save_scene(5, Some("s1".to_owned()), 1, &layout);
    server.take_requests(&overlay.conn);
    let commands = server.compositor.scene_management.drain_commands();
    let [SceneManagementCommand::Save { ticket, .. }] = commands.as_slice() else {
        panic!("a save must queue one command, got {commands:?}");
    };

    server
        .compositor
        .scene_management
        .scene_result(*ticket, SceneOutcome::Conflict, None);
    server.send_events();
    overlay.read_events();

    assert_eq!(overlay.client.heard, ["scene_result 5 Conflict None"]);
}

#[test]
fn a_bound_overlay_hears_the_slot_grid_first() {
    let (mut server, mut overlay) = Server::new(Product::Bmc100);
    server.send_events();
    overlay.read_events();

    assert_eq!(overlay.client.heard, ["slot_grid 4x2"]);
}

#[test]
fn a_bound_overlay_hears_the_lists_bmc_sent_before() {
    let display_scenes = vec![SceneListItem {
        id: "s1".to_owned(),
        widgets: Vec::new(),
        revision: 1,
        enabled: true,
        current: false,
    }];
    let (mut server, first) = Server::deck();
    server
        .compositor
        .scene_management
        .set_scenes(display_scenes);
    drop(first);

    let mut overlay = server.connect();
    server.send_events();
    overlay.read_events();

    assert_eq!(
        overlay.client.heard,
        [
            "slot_grid 4x2",
            "scenes_begin",
            "scene s1 r1 on=1 current=0",
            "scenes_done"
        ]
    );
}

#[test]
fn only_a_display_with_a_slot_grid_offers_scene_management() {
    let offered = |product| Server::new(product).1.client.offered;

    assert_eq!(
        (offered(Product::Bmc100), offered(Product::Bmm101)),
        (true, false)
    );
}
