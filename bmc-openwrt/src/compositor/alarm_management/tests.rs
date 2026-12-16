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

use ::deck_alarm_management_v1::client::deck_alarm_management_v1 as client_api;
use bmc::compositor::{
    AlarmDraft, AlarmEdit, AlarmListItem, AlarmManagementCommand, AlarmNextRing, AlarmOutcome,
    RingKind,
};
use bmc_platform::{HardwareProfile, Product};
use bmc_shared_time::time::WeekDay;
use smithay::reexports::wayland_server::Display;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::{wl_callback, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

use crate::compositor::state::{ClientState, CompositorState};

#[derive(Default)]
struct TestClient {
    alarms: Option<client_api::DeckAlarmManagementV1>,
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
            && interface == "deck_alarm_management_v1"
        {
            state.alarms = Some(registry.bind(name, version.min(1), qh, ()));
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

impl Dispatch<client_api::DeckAlarmManagementV1, ()> for TestClient {
    fn event(
        state: &mut Self,
        _: &client_api::DeckAlarmManagementV1,
        event: client_api::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use client_api::Event;
        state.heard.push(match event {
            Event::AlarmsBegin => "alarms_begin".to_owned(),
            Event::Alarm {
                id,
                hour,
                minute,
                days,
                enabled,
                next_ring_utc,
                next_ring_weekday,
                ring_kind,
            } => {
                let days = days
                    .into_result()
                    .expect("BUG: the compositor sends known days");
                let weekday = next_ring_weekday
                    .into_result()
                    .expect("BUG: the compositor sends a known weekday");
                let kind = ring_kind
                    .into_result()
                    .expect("BUG: the compositor sends a known ring kind");
                format!(
                    "alarm {id} {hour:02}:{minute:02} days={:#b} on={enabled} \
                     ring={next_ring_utc} weekday={weekday:?} kind={kind:?}",
                    days.bits()
                )
            }
            Event::AlarmsDone => "alarms_done".to_owned(),
            Event::AlarmResult {
                serial,
                outcome,
                id,
            } => format!("alarm_result {serial} {outcome:?} {id:?}"),
            Event::DraftRing {
                serial,
                next_ring_utc,
            } => format!("draft_ring {serial} {next_ring_utc}"),
            other => panic!("BUG: unexpected deck_alarm_management_v1 event {other:?}"),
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
    fn alarms(&self) -> &client_api::DeckAlarmManagementV1 {
        self.client
            .alarms
            .as_ref()
            .expect("BUG: a Deck offers alarm management")
    }

    fn heard(&self) -> &[String] {
        &self.client.heard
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

/// The compositor's end.
struct Server {
    display: Display<CompositorState>,
    compositor: CompositorState,
}

impl Server {
    fn new(product: Product) -> Self {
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
        Self {
            display,
            compositor,
        }
    }

    /// Connects an overlay that binds the global where it is offered.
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
        // The registry's globals, then the bind and what it replays, each closed by a sync's `done`,
        // so a round the server has nothing to say in still returns.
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

/// A Deck's compositor with one overlay connected.
fn deck() -> (Server, Overlay) {
    let mut server = Server::new(Product::Bmc100);
    let overlay = server.connect();
    (server, overlay)
}

fn morning_alarm() -> AlarmListItem {
    AlarmListItem {
        id: "morning".to_owned(),
        hour: 6,
        minute: 30,
        days_mask: 0b001_1111,
        enabled: true,
        next_ring: Some(AlarmNextRing {
            utc_seconds: 1_800_000_000,
            weekday: WeekDay::Tuesday,
            kind: RingKind::Snoozed,
        }),
    }
}

const MORNING_LIST: [&str; 3] = [
    "alarms_begin",
    "alarm morning 06:30 days=0b11111 on=1 ring=1800000000 weekday=Tuesday kind=Snoozed",
    "alarms_done",
];

#[test]
fn only_a_product_with_alarms_offers_to_manage_them() {
    let offered = |product| Server::new(product).connect().client.alarms.is_some();
    assert_eq!(
        (offered(Product::Bmc100), offered(Product::Bmm101)),
        (true, false)
    );
}

#[test]
fn a_late_binder_is_replayed_the_list() {
    let mut server = Server::new(Product::Bmc100);
    server
        .compositor
        .alarm_management
        .set_alarms(vec![morning_alarm()]);

    assert_eq!(server.connect().heard(), MORNING_LIST);
}

#[test]
fn a_binder_hears_no_list_until_bmc_sends_one() {
    let (mut server, mut overlay) = deck();
    assert!(overlay.heard().is_empty(), "{:?}", overlay.heard());

    server
        .compositor
        .alarm_management
        .set_alarms(vec![morning_alarm()]);
    server.send_events();
    overlay.read_events();

    assert_eq!(overlay.heard(), MORNING_LIST);
}

#[test]
fn an_edit_is_answered_under_its_serial() {
    let (mut server, mut overlay) = deck();
    overlay
        .alarms()
        .add_alarm(42, 7, 0, client_api::Days::empty());
    server.take_requests(&overlay.conn);

    let commands = server.compositor.alarm_management.drain_commands();
    let [AlarmManagementCommand::Edit { ticket, edit }] = commands.as_slice() else {
        panic!("an add_alarm must queue one edit, got {commands:?}");
    };
    assert_eq!(
        *edit,
        AlarmEdit::Add(AlarmDraft {
            hour: 7,
            minute: 0,
            days_mask: 0
        })
    );
    server.compositor.alarm_management.alarm_result(
        *ticket,
        AlarmOutcome::Ok,
        Some("new".to_owned()),
    );
    server.send_events();
    overlay.read_events();

    assert_eq!(
        overlay.heard(),
        [r#"alarm_result 42 Value(Ok) Some("new")"#]
    );
}

/// Every tray counts its serials from the same number, a restarted one again,
/// so an answer sent to another would read as its own.
#[test]
fn an_answer_reaches_only_the_overlay_that_asked() {
    let (mut server, mut asker) = deck();
    let mut other = server.connect();
    asker.alarms().add_alarm(1, 7, 0, client_api::Days::empty());
    server.take_requests(&asker.conn);
    other.alarms().add_alarm(1, 8, 0, client_api::Days::empty());
    server.take_requests(&other.conn);

    let commands = server.compositor.alarm_management.drain_commands();
    let [
        AlarmManagementCommand::Edit { ticket, .. },
        AlarmManagementCommand::Edit { .. },
    ] = commands.as_slice()
    else {
        panic!("each add_alarm must queue one edit, got {commands:?}");
    };
    server
        .compositor
        .alarm_management
        .alarm_result(*ticket, AlarmOutcome::Failed, None);
    server.send_events();
    asker.read_events();
    other.read_events();

    assert_eq!(asker.heard(), ["alarm_result 1 Value(Failed) None"]);
    assert!(other.heard().is_empty(), "{:?}", other.heard());
}

#[test]
fn a_drafts_ring_is_answered_under_its_serial() {
    let (mut server, mut overlay) = deck();
    overlay
        .alarms()
        .query_draft_ring(43, 7, 5, client_api::Days::Monday);
    server.take_requests(&overlay.conn);

    let commands = server.compositor.alarm_management.drain_commands();
    let [AlarmManagementCommand::QueryDraftRing { ticket, draft }] = commands.as_slice() else {
        panic!("a query_draft_ring must queue one question, got {commands:?}");
    };
    assert_eq!(
        *draft,
        AlarmDraft {
            hour: 7,
            minute: 5,
            days_mask: 0b1
        }
    );
    server
        .compositor
        .alarm_management
        .draft_ring(*ticket, Some(1_800_000_000));
    server.send_events();
    overlay.read_events();

    assert_eq!(overlay.heard(), ["draft_ring 43 1800000000"]);
}

#[test]
fn requests_bmc_never_received_are_still_answered() {
    let (mut server, mut overlay) = deck();
    overlay.alarms().remove_alarm(9, "morning".to_owned());
    overlay
        .alarms()
        .query_draft_ring(10, 7, 0, client_api::Days::empty());
    server.take_requests(&overlay.conn);

    for command in server.compositor.alarm_management.drain_commands() {
        server
            .compositor
            .alarm_management
            .refuse_undelivered(&command);
    }
    server.send_events();
    overlay.read_events();

    assert_eq!(
        overlay.heard(),
        [
            r#"alarm_result 9 Value(Failed) Some("morning")"#,
            "draft_ring 10 0"
        ]
    );
}
