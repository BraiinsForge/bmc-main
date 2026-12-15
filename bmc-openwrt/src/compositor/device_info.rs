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

//! Server state and dispatch for the `deck_device_info_v1` protocol.
//!
//! Tracks the bound `deck_device_info_v1` resources (one per overlay client)
//! and the last device state, setup progress, and access point,
//! replayed on bind so a late-binding overlay starts from the complete picture.

use ::deck_device_info_v1::server::deck_device_info_v1::{
    self, DeckDeviceInfoV1, DeviceState, SetupState,
};
use bmc::compositor::{AccessPointInfo, DeviceInfoCommand, SetupProgress};
use bmc::manager::BmcState;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::state::CompositorState;
use super::wire_text::wire_text;

fn device_state_wire(state: BmcState) -> DeviceState {
    match state {
        BmcState::FactoryDefault => DeviceState::FactoryDefault,
        BmcState::SetupPending => DeviceState::SetupPending,
        // The wire has no "no setup flow" state: a device without one behaves
        // like a provisioned one for every screen.
        BmcState::Operational | BmcState::Unsupported => DeviceState::Operational,
        BmcState::WifiReconfiguration => DeviceState::WifiReconfiguration,
    }
}

/// Map the internal progress to the wire enum and its SSID argument.
fn setup_progress_wire(progress: &SetupProgress) -> (SetupState, String) {
    match progress {
        SetupProgress::Idle => (SetupState::Idle, String::new()),
        SetupProgress::ConnectingToWifi { wifi_ssid } => {
            (SetupState::ConnectingToWifi, wire_text(wifi_ssid.as_str()))
        }
        SetupProgress::SwitchingUplink => (SetupState::SwitchingUplink, String::new()),
        SetupProgress::WifiConnectionSuccess => (SetupState::WifiConnectionSuccess, String::new()),
        SetupProgress::WifiConnectionFailed => (SetupState::WifiConnectionFailed, String::new()),
        SetupProgress::WifiReconfigSuccess => (SetupState::WifiReconfigSuccess, String::new()),
        SetupProgress::DeviceSetupSuccess => (SetupState::DeviceSetupSuccess, String::new()),
        SetupProgress::UnexpectedError { restarting: false } => {
            (SetupState::UnexpectedError, String::new())
        }
        SetupProgress::UnexpectedError { restarting: true } => {
            (SetupState::UnexpectedErrorRestarting, String::new())
        }
    }
}

/// SSID and setup-URL wire arguments; both empty means the AP is down.
fn access_point_wire(ap: Option<&AccessPointInfo>) -> (String, String) {
    ap.map_or_else(
        || (String::new(), String::new()),
        |ap| {
            (
                wire_text(ap.ssid.as_str()),
                wire_text(ap.setup_url.as_str()),
            )
        },
    )
}

/// Whether the on-bind replay carries `progress`, or downgrades it to `idle`.
///
/// A replay carries only steps a client cannot reconstruct on its own.
/// A finished setup or reconfiguration is an announcement: replaying it makes
/// a later binder congratulate the user again, long after the fact.
fn replayable(progress: &SetupProgress) -> bool {
    match progress {
        // Nothing else on the wire says the device is stuck.
        SetupProgress::UnexpectedError { .. }
        // Mid-switchover the lifecycle still reads FactoryDefault, whose
        // screen advertises an access point already being torn down.
        | SetupProgress::ConnectingToWifi { .. }
        | SetupProgress::SwitchingUplink => true,
        SetupProgress::Idle
        | SetupProgress::WifiConnectionSuccess
        | SetupProgress::WifiConnectionFailed
        | SetupProgress::WifiReconfigSuccess
        | SetupProgress::DeviceSetupSuccess => false,
    }
}

/// Whether delivering `state` hands out the operational boot sequence.
/// Only an operational boot has connect screens to run; the setup states drive
/// screens that reflect a standing condition, re-derived on every bind.
fn delivers_boot_flow(state: BmcState) -> bool {
    match state {
        BmcState::Operational | BmcState::Unsupported => true,
        BmcState::FactoryDefault | BmcState::SetupPending | BmcState::WifiReconfiguration => false,
    }
}

/// Tracks bound device-info resources and the values replayed to late binders.
#[derive(Debug)]
pub struct DeviceInfoState {
    pub resources: Vec<DeckDeviceInfoV1>,
    /// `None` until bmc reports the first state; nothing is replayed then,
    /// so an overlay bound before bmc is up keeps waiting
    /// instead of acting on a guessed lifecycle state.
    last_device_state: Option<BmcState>,
    last_setup_progress: SetupProgress,
    last_access_point: Option<AccessPointInfo>,
    /// Latches once an `Operational` state reaches a client, and then rides
    /// every later `device_state` event: a client binding after the boot screens
    /// have run must not restart them. Riding every event, not only the bind,
    /// is what keeps it immune to the client-side latest-wins slots.
    boot_flow_delivered: bool,
    pending_commands: Vec<DeviceInfoCommand>,
}

impl Default for DeviceInfoState {
    fn default() -> Self {
        Self {
            resources: Vec::new(),
            last_device_state: None,
            last_setup_progress: SetupProgress::Idle,
            last_access_point: None,
            boot_flow_delivered: false,
            pending_commands: Vec::new(),
        }
    }
}

impl DeviceInfoState {
    /// Drop dead resources. The disconnect backstop: a client that vanishes
    /// without a `destroy` is reaped here on the next emit.
    fn prune(&mut self) {
        self.resources.retain(Resource::is_alive);
    }

    /// Remove a session by resource identity, on its `destroy` request.
    fn remove(&mut self, resource: &DeckDeviceInfoV1) {
        self.resources.retain(|r| r != resource);
    }

    pub fn set_device_state(&mut self, state: BmcState) {
        self.prune();
        self.last_device_state = Some(state);
        let delivered = self.boot_flow_delivered;
        for r in &self.resources {
            r.device_state(device_state_wire(state), u32::from(delivered));
        }
        self.mark_boot_flow_delivered(state);
    }

    /// Latch the flag once a state carrying the boot sequence has actually
    /// reached someone. Gated on a live resource, so a broadcast into the void
    /// — bmc up before the overlay host — does not burn the one boot sequence.
    fn mark_boot_flow_delivered(&mut self, state: BmcState) {
        if delivers_boot_flow(state) && !self.resources.is_empty() {
            self.boot_flow_delivered = true;
        }
    }

    pub fn set_setup_progress(&mut self, progress: SetupProgress) {
        self.prune();
        let (state, ssid) = setup_progress_wire(&progress);
        self.last_setup_progress = progress;
        for r in &self.resources {
            r.setup_progress(state, ssid.clone());
        }
    }

    pub fn set_access_point(&mut self, ap: Option<AccessPointInfo>) {
        self.prune();
        let (ssid, url) = access_point_wire(ap.as_ref());
        self.last_access_point = ap;
        for r in &self.resources {
            r.access_point(ssid.clone(), url.clone());
        }
    }

    /// Ask every live v2 overlay to show the device address.
    /// Nothing is cached and nothing is replayed (see protocol XML descriptions).
    pub fn report_ip(&mut self) {
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            r.report_ip();
        }
    }

    /// Tell every live v3 overlay its `finish_setup` was not carried out.
    /// Nothing is cached and nothing is replayed (see protocol XML descriptions).
    pub fn finish_setup_failed(&mut self) {
        self.prune();
        for r in self
            .resources
            .iter()
            .filter(|r| r.version() >= deck_device_info_v1::EVT_FINISH_SETUP_FAILED_SINCE)
        {
            r.finish_setup_failed();
        }
    }

    pub fn drain_commands(&mut self) -> Vec<DeviceInfoCommand> {
        std::mem::take(&mut self.pending_commands)
    }

    /// Replay the cached values to a freshly bound resource so a late binder
    /// starts from the complete picture instead of waiting for the next
    /// change. Announcement steps are downgraded to `idle` (see `replayable`),
    /// and the lifecycle state carries whether a boot sequence already ran.
    fn replay(&mut self, resource: &DeckDeviceInfoV1) {
        if let Some(state) = self.last_device_state {
            resource.device_state(
                device_state_wire(state),
                u32::from(self.boot_flow_delivered),
            );
            // Delivery is certain here: the resource just written to is this bind's own,
            // not one the broadcast path merely hopes is listening.
            if delivers_boot_flow(state) {
                self.boot_flow_delivered = true;
            }
        }
        let progress = if replayable(&self.last_setup_progress) {
            self.last_setup_progress.clone()
        } else {
            SetupProgress::Idle
        };
        let (state, ssid) = setup_progress_wire(&progress);
        resource.setup_progress(state, ssid);
        let (ssid, url) = access_point_wire(self.last_access_point.as_ref());
        resource.access_point(ssid, url);
    }
}

impl GlobalDispatch<DeckDeviceInfoV1, ()> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckDeviceInfoV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        state.device_info.replay(&resource);
        state.device_info.resources.push(resource);
    }
}

impl Dispatch<DeckDeviceInfoV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckDeviceInfoV1,
        request: deck_device_info_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            deck_device_info_v1::Request::Destroy => state.device_info.remove(resource),
            deck_device_info_v1::Request::FinishSetup => state
                .device_info
                .pending_commands
                .push(DeviceInfoCommand::FinishSetup),
            other => tracing::warn!("Unknown deck_device_info_v1 request: {other:?}"),
        }
    }
}

/// Advertise the `deck_device_info_v1` global.
pub fn create_global(display: &DisplayHandle) {
    display.create_global::<CompositorState, DeckDeviceInfoV1, ()>(
        DeckDeviceInfoV1::interface().version,
        (),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_progress_wire_carries_ssid_only_while_connecting() {
        let (state, ssid) = setup_progress_wire(&SetupProgress::ConnectingToWifi {
            wifi_ssid: "HomeNet".to_owned(),
        });
        assert_eq!(
            (state, ssid.as_str()),
            (SetupState::ConnectingToWifi, "HomeNet")
        );

        let (state, ssid) = setup_progress_wire(&SetupProgress::WifiConnectionSuccess);
        assert_eq!(
            (state, ssid.as_str()),
            (SetupState::WifiConnectionSuccess, "")
        );
    }

    #[test]
    fn access_point_wire_sends_empty_strings_when_down() {
        assert_eq!(access_point_wire(None), (String::new(), String::new()));
    }

    #[test]
    fn only_unreconstructable_steps_survive_a_replay() {
        assert!(replayable(&SetupProgress::UnexpectedError {
            restarting: false
        }));
        assert!(replayable(&SetupProgress::UnexpectedError {
            restarting: true
        }));
        assert!(replayable(&SetupProgress::ConnectingToWifi {
            wifi_ssid: "HomeNet".to_owned()
        }));
        assert!(replayable(&SetupProgress::SwitchingUplink));
        assert!(!replayable(&SetupProgress::DeviceSetupSuccess));
        assert!(!replayable(&SetupProgress::WifiReconfigSuccess));
        assert!(!replayable(&SetupProgress::WifiConnectionSuccess));
        assert!(!replayable(&SetupProgress::WifiConnectionFailed));
        assert!(!replayable(&SetupProgress::Idle));
    }

    #[test]
    fn each_fatal_keeps_its_own_wire_entry() {
        assert_eq!(
            setup_progress_wire(&SetupProgress::UnexpectedError { restarting: false }).0,
            SetupState::UnexpectedError
        );
        assert_eq!(
            setup_progress_wire(&SetupProgress::UnexpectedError { restarting: true }).0,
            SetupState::UnexpectedErrorRestarting
        );
    }

    #[test]
    fn a_broadcast_with_no_client_does_not_burn_the_boot_flow() {
        // bmc up before the overlay host: the sequence is still owed.
        let mut s = DeviceInfoState::default();
        s.set_device_state(BmcState::Operational);
        assert!(!s.boot_flow_delivered);
    }

    #[test]
    fn only_an_operational_state_delivers_the_boot_flow() {
        assert!(delivers_boot_flow(BmcState::Operational));
        assert!(!delivers_boot_flow(BmcState::FactoryDefault));
        assert!(!delivers_boot_flow(BmcState::SetupPending));
        assert!(!delivers_boot_flow(BmcState::WifiReconfiguration));
    }
}

/// Drives a real in-process Wayland client/server handshake over a
/// `UnixStream::pair()` so the on-bind replay is checked as the client sees it:
/// which events arrive, in which order, and with which arguments. Asserting the
/// caches instead would pass just as happily with `replay` sending nothing.
#[cfg(test)]
mod replay_wire_test {
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use ::deck_device_info_v1::client::deck_device_info_v1::{
        self as client_api, DeviceState, SetupState,
    };
    use bmc::compositor::{AccessPointInfo, DeviceInfoCommand, SetupProgress};
    use bmc::manager::BmcState;
    use smithay::reexports::wayland_server::Display;
    use wayland_client::protocol::{wl_callback, wl_registry};
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

    use crate::compositor::state::{ClientState, CompositorState};

    /// One replayed event, flattened to the arguments the overlay reads.
    #[derive(Debug, PartialEq, Eq)]
    enum Seen {
        DeviceState {
            state: u32,
            boot_flow_delivered: u32,
        },
        SetupProgress {
            state: u32,
            wifi_ssid: String,
        },
        AccessPoint {
            ssid: String,
            setup_url: String,
        },
        ReportIp,
        FinishSetupFailed,
    }

    struct TestClient {
        /// The interface version this client asks for, capped by the advertised one.
        /// Below 2 it stands in for an overlay binary built before `report_ip` existed.
        bind_version: u32,
        feed: Option<client_api::DeckDeviceInfoV1>,
        seen: Vec<Seen>,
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
                && interface == "deck_device_info_v1"
            {
                state.feed = Some(registry.bind::<client_api::DeckDeviceInfoV1, _, _>(
                    name,
                    version.min(state.bind_version),
                    qh,
                    (),
                ));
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

    impl Dispatch<client_api::DeckDeviceInfoV1, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &client_api::DeckDeviceInfoV1,
            event: client_api::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let seen = match event {
                client_api::Event::DeviceState {
                    state: value,
                    boot_flow_delivered,
                } => Seen::DeviceState {
                    state: value.into(),
                    boot_flow_delivered,
                },
                client_api::Event::SetupProgress {
                    state: value,
                    wifi_ssid,
                } => Seen::SetupProgress {
                    state: value.into(),
                    wifi_ssid,
                },
                client_api::Event::AccessPoint { ssid, setup_url } => {
                    Seen::AccessPoint { ssid, setup_url }
                }
                client_api::Event::ReportIp => Seen::ReportIp,
                client_api::Event::FinishSetupFailed => Seen::FinishSetupFailed,
                other => panic!("BUG: unexpected deck_device_info_v1 event {other:?}"),
            };
            state.seen.push(seen);
        }
    }

    /// A compositor with its globals up and no client attached yet.
    fn compositor() -> (Display<CompositorState>, CompositorState) {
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
        (display, compositor)
    }

    /// A client that has bound the feed, kept alive
    /// so events broadcast after the bind can be collected too.
    struct Bound {
        conn: Connection,
        queue: EventQueue<TestClient>,
        client: TestClient,
    }

    impl Bound {
        /// Drop the bind's replay, dispatch one more round,
        /// and return what arrived in that round alone.
        fn collect_next(
            &mut self,
            display: &mut Display<CompositorState>,
            compositor: &mut CompositorState,
        ) -> Vec<Seen> {
            self.client.seen.clear();
            // The sync's `done` gives the round traffic even when the server has nothing to say,
            // so an event that never comes fails the assertion
            // instead of blocking the dispatch forever.
            self.conn.display().sync(&self.queue.handle(), ());
            pump(
                display,
                compositor,
                &self.conn,
                &mut self.queue,
                &mut self.client,
            );
            std::mem::take(&mut self.client.seen)
        }
    }

    /// Bind `deck_device_info_v1` at the current version from a fresh client,
    /// leaving the bind's own replay in `client.seen`.
    fn bind(display: &mut Display<CompositorState>, compositor: &mut CompositorState) -> Bound {
        bind_at(display, compositor, 3)
    }

    fn bind_at(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        version: u32,
    ) -> Bound {
        let (server_stream, client_stream) =
            UnixStream::pair().expect("BUG: unix socket pair should be creatable");
        display
            .handle()
            .insert_client(server_stream, Arc::new(ClientState::default()))
            .expect("BUG: test client stream should be insertable into a fresh display");

        let conn = Connection::from_socket(client_stream)
            .expect("BUG: test client socket should form a valid connection");
        let mut queue: EventQueue<TestClient> = conn.new_event_queue();
        let qh = queue.handle();
        let mut client = TestClient {
            bind_version: version,
            feed: None,
            seen: Vec::new(),
        };

        conn.display().get_registry(&qh, ());
        pump(display, compositor, &conn, &mut queue, &mut client);
        assert!(
            client.feed.is_some(),
            "BUG: deck_device_info_v1 global should have been advertised"
        );
        // The bind itself, then the three events the server replayed to it.
        pump(display, compositor, &conn, &mut queue, &mut client);

        Bound {
            conn,
            queue,
            client,
        }
    }

    /// Bind `deck_device_info_v1` from a fresh client and return what the bind
    /// replayed, in arrival order.
    fn bind_and_collect(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
    ) -> Vec<Seen> {
        bind(display, compositor).client.seen
    }

    fn pump(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
        queue: &mut EventQueue<TestClient>,
        client: &mut TestClient,
    ) {
        conn.flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        display
            .dispatch_clients(compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
        display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
        queue
            .blocking_dispatch(client)
            .expect("BUG: test client dispatch should succeed once the server has replied");
    }

    #[test]
    fn a_bind_replays_the_three_events_the_overlay_needs() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::FactoryDefault);
        compositor
            .device_info
            .set_setup_progress(SetupProgress::ConnectingToWifi {
                wifi_ssid: "HomeNet".to_owned(),
            });
        compositor
            .device_info
            .set_access_point(Some(AccessPointInfo {
                ssid: "Deck setup".to_owned(),
                setup_url: "http://10.0.0.21/".to_owned(),
            }));

        assert_eq!(
            bind_and_collect(&mut display, &mut compositor),
            vec![
                Seen::DeviceState {
                    state: DeviceState::FactoryDefault as u32,
                    boot_flow_delivered: 0,
                },
                Seen::SetupProgress {
                    state: SetupState::ConnectingToWifi as u32,
                    wifi_ssid: "HomeNet".to_owned(),
                },
                Seen::AccessPoint {
                    ssid: "Deck setup".to_owned(),
                    setup_url: "http://10.0.0.21/".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_name_holding_a_nul_reaches_a_client_with_the_nul_replaced() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_setup_progress(SetupProgress::ConnectingToWifi {
                wifi_ssid: "Home\0Net".to_owned(),
            });
        compositor
            .device_info
            .set_access_point(Some(AccessPointInfo {
                ssid: "Deck\0setup".to_owned(),
                setup_url: "http://10.0.0.21/".to_owned(),
            }));

        let replaced = char::REPLACEMENT_CHARACTER;
        assert_eq!(
            bind_and_collect(&mut display, &mut compositor),
            vec![
                Seen::SetupProgress {
                    state: SetupState::ConnectingToWifi as u32,
                    wifi_ssid: format!("Home{replaced}Net"),
                },
                Seen::AccessPoint {
                    ssid: format!("Deck{replaced}setup"),
                    setup_url: "http://10.0.0.21/".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_bind_before_bmc_reports_replays_no_lifecycle_state() {
        let (mut display, mut compositor) = compositor();

        let seen = bind_and_collect(&mut display, &mut compositor);

        assert!(
            !seen
                .iter()
                .any(|event| matches!(event, Seen::DeviceState { .. })),
            "an overlay up before bmc must keep waiting, not act on a guessed state: {seen:?}"
        );
        assert_eq!(
            seen,
            vec![
                Seen::SetupProgress {
                    state: SetupState::Idle as u32,
                    wifi_ssid: String::new(),
                },
                Seen::AccessPoint {
                    ssid: String::new(),
                    setup_url: String::new(),
                },
            ]
        );
    }

    #[test]
    fn a_finished_setup_replays_as_idle_rather_than_congratulating_again() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::SetupPending);
        compositor
            .device_info
            .set_setup_progress(SetupProgress::DeviceSetupSuccess);

        let seen = bind_and_collect(&mut display, &mut compositor);

        assert!(
            seen.contains(&Seen::SetupProgress {
                state: SetupState::Idle as u32,
                wifi_ssid: String::new(),
            }),
            "a late binder must not be told the setup just succeeded: {seen:?}"
        );
    }

    #[test]
    fn the_second_bind_is_told_the_boot_sequence_already_ran() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::Operational);

        let first = bind_and_collect(&mut display, &mut compositor);
        assert!(
            first.contains(&Seen::DeviceState {
                state: DeviceState::Operational as u32,
                boot_flow_delivered: 0,
            }),
            "the first binder is owed the boot sequence: {first:?}"
        );

        let second = bind_and_collect(&mut display, &mut compositor);
        assert!(
            second.contains(&Seen::DeviceState {
                state: DeviceState::Operational as u32,
                boot_flow_delivered: 1,
            }),
            "a client binding after the boot screens ran must not restart them: {second:?}"
        );
    }

    #[test]
    fn report_ip_reaches_a_bound_overlay() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::Operational);
        let mut bound = bind(&mut display, &mut compositor);

        compositor.device_info.report_ip();

        assert_eq!(
            bound.collect_next(&mut display, &mut compositor),
            vec![Seen::ReportIp]
        );
    }

    #[test]
    fn a_v1_client_is_spared_the_report_ip_it_never_asked_for() {
        // The server advertises 2 and nothing downstream checks `since` on an outgoing event,
        // so the filter in `report_ip` is all that keeps an older overlay binary
        // from a protocol error on the first press.
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::Operational);
        let mut bound = bind_at(&mut display, &mut compositor, 1);

        compositor.device_info.report_ip();

        assert_eq!(bound.collect_next(&mut display, &mut compositor), vec![]);
    }

    #[test]
    fn a_finish_setup_from_the_overlay_is_handed_to_bmc() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::SetupPending);
        let mut bound = bind(&mut display, &mut compositor);

        bound
            .client
            .feed
            .as_ref()
            .expect("BUG: bind leaves the feed bound")
            .finish_setup();
        bound.collect_next(&mut display, &mut compositor);

        assert_eq!(
            compositor.device_info.drain_commands(),
            vec![DeviceInfoCommand::FinishSetup]
        );
    }

    #[test]
    fn finish_setup_failed_reaches_a_bound_overlay() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::SetupPending);
        let mut bound = bind(&mut display, &mut compositor);

        compositor.device_info.finish_setup_failed();

        assert_eq!(
            bound.collect_next(&mut display, &mut compositor),
            vec![Seen::FinishSetupFailed]
        );
    }

    #[test]
    fn a_v2_client_is_spared_the_finish_setup_failed_it_never_asked_for() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::SetupPending);
        let mut bound = bind_at(&mut display, &mut compositor, 2);

        compositor.device_info.finish_setup_failed();

        assert_eq!(bound.collect_next(&mut display, &mut compositor), vec![]);
    }

    #[test]
    fn a_report_ip_nobody_was_listening_for_is_not_replayed() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_device_state(BmcState::Operational);
        compositor.device_info.report_ip();

        let seen = bind_and_collect(&mut display, &mut compositor);

        assert!(
            !seen.contains(&Seen::ReportIp),
            "a press is spent on delivery; a client binding later never asked: {seen:?}"
        );
    }

    #[test]
    fn an_access_point_that_went_down_replays_as_empty_strings() {
        let (mut display, mut compositor) = compositor();
        compositor
            .device_info
            .set_access_point(Some(AccessPointInfo {
                ssid: "Deck setup".to_owned(),
                setup_url: "http://10.0.0.21/".to_owned(),
            }));
        compositor.device_info.set_access_point(None);

        let seen = bind_and_collect(&mut display, &mut compositor);

        assert!(
            seen.contains(&Seen::AccessPoint {
                ssid: String::new(),
                setup_url: String::new(),
            }),
            "an AP that is down must not replay its old SSID: {seen:?}"
        );
    }
}
