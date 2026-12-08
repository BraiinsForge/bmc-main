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

//! Server state and dispatch for `deck_wifi_setup_v1`.
//!
//! Remembers whether a client has joined the setup AP, to replay it on bind,
//! buffers the overlay's requests as [`WifiSetupCommand`]s,
//! and holds each join's object until bmc answers it.

use std::collections::HashMap;

use ::deck_wifi_setup_v1::server::deck_wifi_join_v1::{self, DeckWifiJoinV1};
use ::deck_wifi_setup_v1::server::deck_wifi_setup_v1::{self, DeckWifiSetupV1};
use bmc::compositor::{
    WifiConnectDecline, WifiJoinAnswer, WifiJoinId, WifiScanAnswer, WifiSetupCommand,
};
use bmc_net_types::wifi::EncryptionType;
use bmc_platform::{HardwareProfile, Product};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::state::CompositorState;
use super::wire_text::wire_text;

#[derive(Debug, Default)]
pub struct WifiSetupState {
    pub resources: Vec<DeckWifiSetupV1>,
    pub setup_client: bool,
    pub pending_commands: Vec<WifiSetupCommand>,
    joins: HashMap<WifiJoinId, DeckWifiJoinV1>,
    next_join: u64,
}

impl WifiSetupState {
    /// A client that vanishes without a `destroy` is reaped on the next emit.
    fn prune(&mut self) {
        self.resources.retain(Resource::is_alive);
    }

    pub fn drain_commands(&mut self) -> Vec<WifiSetupCommand> {
        std::mem::take(&mut self.pending_commands)
    }

    /// Answer a scan: its entries, then the `scan_done`
    /// that closes them, or one `scan_failed`.
    pub fn scan(&mut self, answer: &WifiScanAnswer) {
        self.prune();
        for r in &self.resources {
            match answer {
                WifiScanAnswer::Found(entries) => {
                    for entry in entries {
                        r.network(
                            entry.id,
                            wire_text(entry.ssid.as_str()),
                            entry.signal_dbm,
                            u32::from(entry.secured),
                        );
                    }
                    r.scan_done();
                }
                WifiScanAnswer::Failed => r.scan_failed(),
            }
        }
    }

    pub fn set_setup_client(&mut self, joined: bool) {
        if self.setup_client == joined {
            return;
        }
        self.setup_client = joined;
        self.prune();
        for r in &self.resources {
            r.setup_client(u32::from(joined));
        }
    }

    fn hold_join(&mut self, join: DeckWifiJoinV1) -> WifiJoinId {
        let id = WifiJoinId(self.next_join);
        self.next_join += 1;
        self.joins.insert(id, join);
        id
    }

    /// Send `answer` on the join `join` names, which destroys its object.
    pub fn answer_join(&mut self, join: WifiJoinId, answer: WifiJoinAnswer) {
        let Some(resource) = self.joins.remove(&join) else {
            return;
        };
        match answer {
            WifiJoinAnswer::Started => resource.started(),
            WifiJoinAnswer::Declined(reason) => resource.declined(decline_reason(reason)),
        }
    }

    /// Answer the join of a command bmc never received, so its overlay is not left waiting.
    pub fn decline_undelivered(&mut self, command: &WifiSetupCommand) {
        match command {
            WifiSetupCommand::Connect { join, .. }
            | WifiSetupCommand::ConnectHidden { join, .. } => {
                let unavailable = WifiJoinAnswer::Declined(WifiConnectDecline::Unavailable);
                self.answer_join(*join, unavailable);
            }
            WifiSetupCommand::Scan => {}
        }
    }

    #[cfg(test)]
    fn held_joins(&self) -> usize {
        self.joins.len()
    }
}

fn decline_reason(reason: WifiConnectDecline) -> deck_wifi_join_v1::DeclineReason {
    use deck_wifi_join_v1::DeclineReason;
    match reason {
        WifiConnectDecline::Busy => DeclineReason::Busy,
        WifiConnectDecline::UnknownNetwork => DeclineReason::UnknownNetwork,
        WifiConnectDecline::NotInSetup => DeclineReason::NotInSetup,
        WifiConnectDecline::MissingPassword => DeclineReason::MissingPassword,
        WifiConnectDecline::MissingName => DeclineReason::MissingName,
        WifiConnectDecline::Unavailable => DeclineReason::Unavailable,
    }
}

impl GlobalDispatch<DeckWifiSetupV1, ()> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckWifiSetupV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        resource.setup_client(u32::from(state.wifi_setup.setup_client));
        state.wifi_setup.resources.push(resource);
    }
}

impl Dispatch<DeckWifiSetupV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckWifiSetupV1,
        request: deck_wifi_setup_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let command = match request {
            deck_wifi_setup_v1::Request::Scan => WifiSetupCommand::Scan,
            deck_wifi_setup_v1::Request::Connect { join, id, password } => {
                let join = state.wifi_setup.hold_join(data_init.init(join, ()));
                WifiSetupCommand::Connect { join, id, password }
            }
            deck_wifi_setup_v1::Request::ConnectHidden {
                join,
                ssid,
                encryption,
                password,
            } => {
                let join = data_init.init(join, ());
                let Some(encryption) = encryption_type(encryption) else {
                    resource.post_error(
                        deck_wifi_setup_v1::Error::InvalidEncryption,
                        "connect_hidden named no encryption entry",
                    );
                    return;
                };
                WifiSetupCommand::ConnectHidden {
                    join: state.wifi_setup.hold_join(join),
                    ssid,
                    encryption,
                    password,
                }
            }
            deck_wifi_setup_v1::Request::Destroy => {
                state.wifi_setup.resources.retain(|r| r != resource);
                return;
            }
            // By opcode: a later request's `Debug` would print its arguments,
            // a secret among them.
            other => {
                tracing::warn!(
                    opcode = other.opcode(),
                    "Unknown deck_wifi_setup_v1 request"
                );
                return;
            }
        };
        state.wifi_setup.pending_commands.push(command);
    }
}

/// The interface has no requests: the compositor sends its one event and destroys it.
impl Dispatch<DeckWifiJoinV1, ()> for CompositorState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &DeckWifiJoinV1,
        _request: deck_wifi_join_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

fn encryption_type(encryption: WEnum<deck_wifi_setup_v1::Encryption>) -> Option<EncryptionType> {
    use deck_wifi_setup_v1::Encryption;
    match encryption.into_result().ok()? {
        Encryption::None => Some(EncryptionType::None),
        Encryption::Wep => Some(EncryptionType::Wep),
        Encryption::WepShared => Some(EncryptionType::WepShared),
        Encryption::Wpa => Some(EncryptionType::Wpa),
        Encryption::WpaWpa2 => Some(EncryptionType::Wpa1_2),
        Encryption::Wpa2 => Some(EncryptionType::Wpa2),
        Encryption::Wpa2Wpa3 => Some(EncryptionType::Wpa2_3),
        _ => None,
    }
}

/// Advertise the `deck_wifi_setup_v1` global on the Deck alone,
/// the one product whose setup was designed to run on its screen,
/// so a client that binds it knows the setup can run here.
pub fn create_global(display: &DisplayHandle, profile: &HardwareProfile) {
    if profile.product == Product::Bmc100 {
        display.create_global::<CompositorState, DeckWifiSetupV1, ()>(
            DeckWifiSetupV1::interface().version,
            (),
        );
    }
}

/// Drives a real in-process Wayland client/server pair,
/// so every message is checked as the overlay sends and sees it.
#[cfg(test)]
mod bind_wire_test {
    use std::io::ErrorKind;
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use ::deck_wifi_setup_v1::client::deck_wifi_join_v1::{self as join_api, DeclineReason};
    use ::deck_wifi_setup_v1::client::deck_wifi_setup_v1 as client_api;
    use bmc::compositor::{
        WifiConnectDecline, WifiJoinAnswer, WifiJoinId, WifiScanAnswer, WifiScanEntry,
        WifiSetupCommand,
    };
    use bmc_platform::{HardwareProfile, Product};
    use smithay::reexports::wayland_server::Display;
    use wayland_client::backend::WaylandError;
    use wayland_client::protocol::wl_registry;
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};

    use crate::compositor::state::{ClientState, CompositorState};

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Heard {
        Network {
            id: u32,
            ssid: String,
            signal_dbm: i32,
            secured: u32,
        },
        ScanDone,
        SetupClient(u32),
        ScanFailed,
        /// The join the test tagged with this number started.
        Started(u32),
        /// The join the test tagged with this number was declined.
        Declined(u32, WEnum<DeclineReason>),
    }

    struct TestClient {
        // How many times the global is bound.
        // Requests go out on the first bind.
        binds: usize,
        wifi_setup: Option<client_api::DeckWifiSetupV1>,
        heard: Vec<Heard>,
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
                && interface == "deck_wifi_setup_v1"
            {
                for _ in 0..state.binds {
                    let bound = registry.bind(name, version.min(1), qh, ());
                    state.wifi_setup.get_or_insert(bound);
                }
            }
        }
    }

    impl Dispatch<client_api::DeckWifiSetupV1, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &client_api::DeckWifiSetupV1,
            event: client_api::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            state.heard.push(match event {
                client_api::Event::Network {
                    id,
                    ssid,
                    signal_dbm,
                    secured,
                } => Heard::Network {
                    id,
                    ssid,
                    signal_dbm,
                    secured,
                },
                client_api::Event::ScanDone => Heard::ScanDone,
                client_api::Event::SetupClient { joined } => Heard::SetupClient(joined),
                client_api::Event::ScanFailed => Heard::ScanFailed,
                other => panic!("BUG: an event this test does not know: {other:?}"),
            });
        }
    }

    impl Dispatch<join_api::DeckWifiJoinV1, u32> for TestClient {
        fn event(
            state: &mut Self,
            _: &join_api::DeckWifiJoinV1,
            event: join_api::Event,
            tag: &u32,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            state.heard.push(match event {
                join_api::Event::Started => Heard::Started(*tag),
                join_api::Event::Declined { reason } => Heard::Declined(*tag, reason),
                other => panic!("BUG: an event this test does not know: {other:?}"),
            });
        }
    }

    struct Wire {
        display: Display<CompositorState>,
        compositor: CompositorState,
        conn: Connection,
        queue: EventQueue<TestClient>,
        client: TestClient,
    }

    impl Wire {
        /// A compositor for `product` and a client that has seen its globals
        /// and bound `deck_wifi_setup_v1` where it is advertised.
        fn bound(product: Product) -> Self {
            Self::bound_times(product, 1)
        }

        fn bound_times(product: Product, binds: usize) -> Self {
            let mut wire = Self::advertised(product, binds);
            // The binds, if there was a global to bind.
            // What they replay is left for `hear`.
            wire.send_requests();
            wire
        }

        /// As [`Self::bound_times`], with the binds
        /// queued on the client but not yet sent.
        fn advertised(product: Product, binds: usize) -> Self {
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
            let (server_stream, client_stream) =
                UnixStream::pair().expect("BUG: unix socket pair should be creatable");
            display
                .handle()
                .insert_client(server_stream, Arc::new(ClientState::default()))
                .expect("BUG: test client stream should be insertable into a fresh display");
            let conn = Connection::from_socket(client_stream)
                .expect("BUG: test client socket should form a valid connection");
            let queue = conn.new_event_queue();
            let mut wire = Self {
                display,
                compositor,
                conn,
                queue,
                client: TestClient {
                    binds,
                    wifi_setup: None,
                    heard: Vec::new(),
                },
            };
            wire.conn.display().get_registry(&wire.queue.handle(), ());
            wire.round_trip();
            wire
        }

        fn round_trip(&mut self) {
            self.conn
                .flush()
                .expect("BUG: test client flush should succeed on a live socket pair");
            self.display
                .dispatch_clients(&mut self.compositor)
                .expect("BUG: test server dispatch should succeed on a live socket pair");
            self.display
                .flush_clients()
                .expect("BUG: test server flush should succeed on a live socket pair");
            self.queue
                .blocking_dispatch(&mut self.client)
                .expect("BUG: test client dispatch should succeed once the server has replied");
        }

        /// Send the client's requests and let the server take them in.
        fn send_requests(&mut self) {
            self.conn
                .flush()
                .expect("BUG: test client flush should succeed on a live socket pair");
            self.display
                .dispatch_clients(&mut self.compositor)
                .expect("BUG: test server dispatch should succeed on a live socket pair");
        }

        /// What the server has sent since, read without waiting for more,
        /// so an emit that sends nothing fails the test rather than hanging it.
        fn hear(&mut self) -> Vec<Heard> {
            self.display
                .flush_clients()
                .expect("BUG: test server flush should succeed on a live socket pair");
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
            std::mem::take(&mut self.client.heard)
        }

        fn wifi_setup(&self) -> &client_api::DeckWifiSetupV1 {
            self.client
                .wifi_setup
                .as_ref()
                .expect("BUG: deck_wifi_setup_v1 should have been advertised")
        }

        /// Ask to join the scanned network `id`, its answer tagged `tag`.
        fn connect(&self, tag: u32, id: u32, password: Option<&str>) {
            self.wifi_setup()
                .connect(id, password.map(str::to_owned), &self.queue.handle(), tag);
        }
    }

    #[test]
    fn the_global_is_offered_on_the_deck_alone() {
        assert!(Wire::bound(Product::Bmc100).client.wifi_setup.is_some());
        for product in [Product::Bfm100, Product::Bmm100, Product::Bmm101] {
            assert!(
                Wire::bound(product).client.wifi_setup.is_none(),
                "{product:?} was offered the on-screen Wi-Fi setup"
            );
        }
    }

    #[test]
    fn a_bind_learns_whether_a_client_has_joined() {
        let mut wire = Wire::advertised(Product::Bmc100, 1);
        wire.compositor.wifi_setup.set_setup_client(true);
        wire.send_requests();
        assert_eq!(wire.hear(), [Heard::SetupClient(1)]);
    }

    #[test]
    fn a_client_reported_joined_twice_is_announced_once() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        wire.compositor.wifi_setup.set_setup_client(true);
        wire.compositor.wifi_setup.set_setup_client(true);
        assert_eq!(wire.hear(), [Heard::SetupClient(1)]);
    }

    #[test]
    fn the_overlay_requests_reach_bmc_as_commands() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.wifi_setup().scan();
        wire.connect(0, 7, Some("hunter22"));
        wire.connect(1, 8, None);
        wire.send_requests();
        assert_eq!(
            wire.compositor.wifi_setup.drain_commands(),
            [
                WifiSetupCommand::Scan,
                WifiSetupCommand::Connect {
                    join: WifiJoinId(0),
                    id: 7,
                    password: Some("hunter22".to_owned())
                },
                WifiSetupCommand::Connect {
                    join: WifiJoinId(1),
                    id: 8,
                    password: None
                },
            ]
        );
    }

    #[test]
    fn a_hidden_connect_reaches_bmc_with_the_encryption_it_named() {
        use bmc_net_types::wifi::EncryptionType;
        use client_api::Encryption;

        let pairs = [
            (Encryption::None, EncryptionType::None),
            (Encryption::Wep, EncryptionType::Wep),
            (Encryption::WepShared, EncryptionType::WepShared),
            (Encryption::Wpa, EncryptionType::Wpa),
            (Encryption::WpaWpa2, EncryptionType::Wpa1_2),
            (Encryption::Wpa2, EncryptionType::Wpa2),
            (Encryption::Wpa2Wpa3, EncryptionType::Wpa2_3),
        ];
        let mut wire = Wire::bound(Product::Bmc100);
        for (sent, _) in pairs {
            wire.wifi_setup().connect_hidden(
                "Hidden".to_owned(),
                sent,
                Some("pass".to_owned()),
                &wire.queue.handle(),
                0,
            );
        }
        wire.send_requests();
        let expected: Vec<_> = (0..)
            .zip(pairs)
            .map(|(join, (_, encryption))| WifiSetupCommand::ConnectHidden {
                join: WifiJoinId(join),
                ssid: "Hidden".to_owned(),
                encryption,
                password: Some("pass".to_owned()),
            })
            .collect();
        assert_eq!(wire.compositor.wifi_setup.drain_commands(), expected);
    }

    #[test]
    fn an_encryption_outside_the_enum_is_refused() {
        assert_eq!(super::encryption_type(WEnum::Unknown(99)), None);
    }

    #[test]
    fn a_scan_arrives_entry_by_entry_and_then_closes() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        wire.compositor.wifi_setup.scan(&WifiScanAnswer::Found(vec![
            WifiScanEntry {
                id: 3,
                ssid: "HomeNet".to_owned(),
                signal_dbm: -48,
                secured: true,
            },
            WifiScanEntry {
                id: 4,
                ssid: "Cafe Guest".to_owned(),
                signal_dbm: -58,
                secured: false,
            },
        ]));
        assert_eq!(
            wire.hear(),
            [
                Heard::Network {
                    id: 3,
                    ssid: "HomeNet".to_owned(),
                    signal_dbm: -48,
                    secured: 1
                },
                Heard::Network {
                    id: 4,
                    ssid: "Cafe Guest".to_owned(),
                    signal_dbm: -58,
                    secured: 0
                },
                Heard::ScanDone,
            ]
        );
    }

    #[test]
    fn a_failed_scan_closes_with_scan_failed_and_no_scan_done() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        wire.compositor.wifi_setup.scan(&WifiScanAnswer::Failed);
        assert_eq!(wire.hear(), [Heard::ScanFailed]);
    }

    #[test]
    fn a_declined_join_carries_its_reason() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        for (tag, (reason, on_the_wire)) in (0..).zip([
            (WifiConnectDecline::Busy, DeclineReason::Busy),
            (
                WifiConnectDecline::UnknownNetwork,
                DeclineReason::UnknownNetwork,
            ),
            (WifiConnectDecline::NotInSetup, DeclineReason::NotInSetup),
            (
                WifiConnectDecline::MissingPassword,
                DeclineReason::MissingPassword,
            ),
            (WifiConnectDecline::MissingName, DeclineReason::MissingName),
            (WifiConnectDecline::Unavailable, DeclineReason::Unavailable),
        ]) {
            wire.connect(tag, 7, None);
            wire.send_requests();
            wire.compositor
                .wifi_setup
                .answer_join(WifiJoinId(tag.into()), WifiJoinAnswer::Declined(reason));
            assert_eq!(
                wire.hear(),
                [Heard::Declined(tag, WEnum::Value(on_the_wire))],
                "{reason:?}"
            );
        }
    }

    #[test]
    fn each_answer_reaches_the_join_it_names_alone() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        wire.connect(10, 7, None);
        wire.connect(11, 8, None);
        wire.send_requests();
        let joins = wire.compositor.wifi_setup.drain_commands();
        let [
            WifiSetupCommand::Connect { join: first, .. },
            WifiSetupCommand::Connect { join: second, .. },
        ] = joins.as_slice()
        else {
            panic!("BUG: two connects make two commands, got {joins:?}");
        };
        wire.compositor
            .wifi_setup
            .answer_join(*second, WifiJoinAnswer::Started);
        wire.compositor
            .wifi_setup
            .answer_join(*first, WifiJoinAnswer::Declined(WifiConnectDecline::Busy));
        assert_eq!(
            wire.hear(),
            [
                Heard::Started(11),
                Heard::Declined(10, WEnum::Value(DeclineReason::Busy)),
            ]
        );
    }

    #[test]
    fn an_answered_join_is_held_no_longer() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        wire.connect(0, 7, None);
        wire.send_requests();
        assert_eq!(wire.compositor.wifi_setup.held_joins(), 1);
        wire.compositor
            .wifi_setup
            .answer_join(WifiJoinId(0), WifiJoinAnswer::Started);
        assert_eq!(
            (wire.hear(), wire.compositor.wifi_setup.held_joins()),
            (vec![Heard::Started(0)], 0)
        );
    }

    #[test]
    fn a_join_bmc_never_received_is_declined_as_unavailable() {
        let mut wire = Wire::bound(Product::Bmc100);
        wire.hear();
        wire.wifi_setup().scan();
        wire.connect(4, 7, None);
        wire.send_requests();
        for command in wire.compositor.wifi_setup.drain_commands() {
            wire.compositor.wifi_setup.decline_undelivered(&command);
        }
        assert_eq!(
            (wire.hear(), wire.compositor.wifi_setup.held_joins()),
            (
                vec![Heard::Declined(4, WEnum::Value(DeclineReason::Unavailable))],
                0
            )
        );
    }

    #[test]
    fn a_scan_reaches_every_binding() {
        let mut wire = Wire::bound_times(Product::Bmc100, 2);
        wire.hear();
        wire.compositor
            .wifi_setup
            .scan(&WifiScanAnswer::Found(vec![WifiScanEntry {
                id: 3,
                ssid: "HomeNet".to_owned(),
                signal_dbm: -48,
                secured: true,
            }]));
        let network = Heard::Network {
            id: 3,
            ssid: "HomeNet".to_owned(),
            signal_dbm: -48,
            secured: 1,
        };
        assert_eq!(
            wire.hear(),
            [network.clone(), Heard::ScanDone, network, Heard::ScanDone]
        );
    }
}
