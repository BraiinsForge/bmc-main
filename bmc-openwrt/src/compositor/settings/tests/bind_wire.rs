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

//! Drives a real in-process Wayland client/server pair, so what a tray is sent is checked as it sees it:
//! a declined restart, as a v3 and a v4 bind each take it, and the version 5 alarm events and answers.

use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use ::deck_settings_v1::client::deck_settings_v1::{self as client_api, DeclineReason};
use bmc::compositor::{
    AlarmDraft, AlarmEdit, AlarmListItem, AlarmNextRing, AlarmOutcome,
    DeclineReason as BmcDeclineReason,
};
use bmc_platform::{HardwareProfile, Product};
use bmc_shared_time::time::{TimeSystem, WeekDay};
use bmc_widget_protocol::SettingUpdate;
use smithay::reexports::wayland_server::Display;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};

use super::super::SettingsAction;
use crate::compositor::state::{ClientState, CompositorState};

#[derive(Default)]
struct TestClient {
    bind_version: u32,
    settings: Option<client_api::DeckSettingsV1>,
    sentences: Vec<String>,
    reasons: Vec<WEnum<DeclineReason>>,
    /// The v5 events, one line each, in arrival order.
    v5_events: Vec<String>,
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
            && interface == "deck_settings_v1"
        {
            state.settings = Some(registry.bind::<client_api::DeckSettingsV1, _, _>(
                name,
                version.min(state.bind_version),
                qh,
                (),
            ));
        }
    }
}

impl Dispatch<client_api::DeckSettingsV1, ()> for TestClient {
    fn event(
        state: &mut Self,
        _: &client_api::DeckSettingsV1,
        event: client_api::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            client_api::Event::RestartDeclined { reason } => state.sentences.push(reason),
            client_api::Event::RestartDeclinedReason { reason } => state.reasons.push(reason),
            client_api::Event::AlarmsBegin => state.v5_events.push("alarms_begin".to_owned()),
            client_api::Event::Alarm {
                id,
                hour,
                minute,
                days_mask,
                enabled,
                next_ring_utc,
                next_ring_weekday,
                snoozed,
            } => state.v5_events.push(format!(
                "alarm {id} {hour:02}:{minute:02} days={days_mask:#b} on={enabled} \
                 ring={next_ring_utc} weekday={next_ring_weekday} snoozed={snoozed}"
            )),
            client_api::Event::AlarmsDone => state.v5_events.push("alarms_done".to_owned()),
            client_api::Event::AlarmResult {
                serial,
                outcome,
                id,
            } => state
                .v5_events
                .push(format!("alarm_result {serial} {outcome:?} {id:?}")),
            client_api::Event::TimeSystem { hour24 } => {
                state.v5_events.push(format!("time_system {hour24}"));
            }
            client_api::Event::DraftRing {
                serial,
                next_ring_utc,
            } => {
                state
                    .v5_events
                    .push(format!("draft_ring {serial} {next_ring_utc}"));
            }
            client_api::Event::SystemVersion { version } => {
                state.v5_events.push(format!("system_version {version}"));
            }
            client_api::Event::FirstDayOfWeek { day } => {
                state.v5_events.push(format!("first_day_of_week {day:?}"));
            }
            client_api::Event::Brightness { .. }
            | client_api::Event::WifiAp { .. }
            | client_api::Event::Capabilities { .. }
            | client_api::Event::Volume { .. }
            | client_api::Event::NightMode { .. }
            | client_api::Event::Preempted { .. }
            | _ => {}
        }
    }
}

/// A tray bound to a fresh compositor over a real socket pair.
struct Wire {
    display: Display<CompositorState>,
    compositor: CompositorState,
    conn: Connection,
    queue: EventQueue<TestClient>,
    client: TestClient,
}

impl Wire {
    /// Bind a tray at `bind_version` to the compositor of `product`,
    /// once `before_bind` has set the compositor up.
    fn bind(
        product: Product,
        bind_version: u32,
        before_bind: impl FnOnce(&mut CompositorState),
    ) -> Self {
        let mut display: Display<CompositorState> =
            Display::new().expect("BUG: test Wayland display should initialize");
        let mut compositor = CompositorState::new(
            &display,
            480,
            1280,
            480,
            1280,
            60_000,
            "test-seat",
            &HardwareProfile::for_product(product),
        );
        before_bind(&mut compositor);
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
            bind_version,
            ..TestClient::default()
        };

        conn.display().get_registry(&qh, ());
        // The registry's globals, then the bind and what it replays.
        for _ in 0..2 {
            conn.flush()
                .expect("BUG: test client flush should succeed on a live socket pair");
            display
                .dispatch_clients(&mut compositor)
                .expect("BUG: test server dispatch should succeed on a live socket pair");
            display
                .flush_clients()
                .expect("BUG: test server flush should succeed on a live socket pair");
            queue
                .blocking_dispatch(&mut client)
                .expect("BUG: test client dispatch should succeed once the server has replied");
        }
        assert!(
            client.settings.is_some(),
            "BUG: deck_settings_v1 global should have been advertised"
        );
        Self {
            display,
            compositor,
            conn,
            queue,
            client,
        }
    }

    fn settings(&self) -> &client_api::DeckSettingsV1 {
        self.client
            .settings
            .as_ref()
            .expect("BUG: bind asserted the settings object")
    }

    fn deliver_requests(&mut self) {
        self.conn
            .flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        self.display
            .dispatch_clients(&mut self.compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
    }

    fn deliver_events(&mut self) {
        self.display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
        // What the server sent is already in the socket. Read only that,
        // so an emit that sends nothing fails the test rather than hanging it.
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

/// What a tray bound at `bind_version` hears of a restart declined for an upgrade in progress.
fn decline_as_seen_at(bind_version: u32) -> TestClient {
    let mut wire = Wire::bind(Product::Bmc100, bind_version, |_| {});
    wire.compositor
        .settings
        .restart_declined(BmcDeclineReason::UpgradeInProgress);
    wire.deliver_events();
    wire.client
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
            weekday: 2,
            snoozed: true,
        }),
    }
}

fn with_alarm_state(compositor: &mut CompositorState) {
    let settings = &mut compositor.settings;
    settings.on_setting(&SettingUpdate::TimeFormat(TimeSystem::Hour24));
    settings.set_alarms(1, vec![morning_alarm()]);
    settings.set_system_version("26.12.0".to_owned());
    settings.on_setting(&SettingUpdate::FirstDayOfWeek(WeekDay::Sunday));
}

#[test]
fn a_v5_tray_is_replayed_the_alarm_state_on_bind() {
    let wire = Wire::bind(Product::Bmc100, 5, with_alarm_state);

    assert_eq!(
        wire.client.v5_events,
        [
            "time_system 1",
            "alarms_begin",
            "alarm morning 06:30 days=0b11111 on=1 ring=1800000000 weekday=2 snoozed=1",
            "alarms_done",
            "system_version 26.12.0",
            "first_day_of_week Value(Sunday)",
        ]
    );
}

#[test]
fn a_v4_tray_hears_nothing_of_alarms() {
    let wire = Wire::bind(Product::Bmc100, 4, with_alarm_state);

    assert!(
        wire.client.v5_events.is_empty(),
        "{:?}",
        wire.client.v5_events
    );
}

#[test]
fn a_changed_first_day_of_week_reaches_a_bound_tray() {
    let mut wire = Wire::bind(Product::Bmc100, 5, with_alarm_state);

    wire.compositor
        .settings
        .on_setting(&SettingUpdate::FirstDayOfWeek(WeekDay::Monday));
    wire.deliver_events();

    assert_eq!(
        wire.client.v5_events.last().map(String::as_str),
        Some("first_day_of_week Value(Monday)")
    );
}

#[test]
fn a_changed_clock_reaches_a_bound_tray() {
    let mut wire = Wire::bind(Product::Bmc100, 5, with_alarm_state);

    wire.compositor
        .settings
        .on_setting(&SettingUpdate::TimeFormat(TimeSystem::Hour12));
    wire.deliver_events();

    assert_eq!(
        wire.client.v5_events.last().map(String::as_str),
        Some("time_system 0")
    );
}

#[test]
fn a_v4_tray_hears_no_change_of_the_v5_state_either() {
    let mut wire = Wire::bind(Product::Bmc100, 4, |_| {});

    with_alarm_state(&mut wire.compositor);
    wire.deliver_events();

    assert!(
        wire.client.v5_events.is_empty(),
        "{:?}",
        wire.client.v5_events
    );
}

/// bmc's watch and a request's answer each send the list, so an older one can arrive last.
#[test]
fn an_alarm_list_not_newer_than_the_last_is_dropped() {
    let mut wire = Wire::bind(Product::Bmc100, 5, |_| {});

    wire.compositor
        .settings
        .set_alarms(2, vec![morning_alarm()]);
    wire.compositor.settings.set_alarms(1, Vec::new());
    wire.compositor
        .settings
        .set_alarms(2, vec![morning_alarm()]);
    wire.deliver_events();

    let lists = wire
        .client
        .v5_events
        .iter()
        .filter(|event| *event == "alarms_begin")
        .count();
    assert_eq!(lists, 1, "{:?}", wire.client.v5_events);
}

#[test]
fn an_alarm_answer_reaches_the_tray_under_its_serial() {
    let mut wire = Wire::bind(Product::Bmc100, 5, |_| {});
    wire.settings().add_alarm(42, 7, 0, 0);
    wire.deliver_requests();

    let actions = wire.compositor.settings.drain_actions();
    let [SettingsAction::Alarm { ticket, edit }] = actions.as_slice() else {
        panic!("an add_alarm must queue one alarm action, got {actions:?}");
    };
    let ticket = *ticket;
    assert_eq!(
        *edit,
        AlarmEdit::Add {
            hour: 7,
            minute: 0,
            days_mask: 0
        }
    );
    wire.compositor
        .settings
        .alarm_result(ticket, AlarmOutcome::Ok, Some("new".to_owned()));
    wire.deliver_events();

    assert_eq!(
        wire.client.v5_events,
        [r#"alarm_result 42 Value(Ok) Some("new")"#]
    );
}

#[test]
fn a_drafts_ring_reaches_the_tray_under_its_serial() {
    let mut wire = Wire::bind(Product::Bmc100, 5, |_| {});
    wire.settings().query_draft_ring(43, 7, 5, 0b1);
    wire.deliver_requests();

    let actions = wire.compositor.settings.drain_actions();
    let [SettingsAction::QueryDraftRing { ticket, draft }] = actions.as_slice() else {
        panic!("a query_draft_ring must queue one question, got {actions:?}");
    };
    assert_eq!(
        *draft,
        AlarmDraft {
            hour: 7,
            minute: 5,
            days_mask: 0b1
        }
    );
    wire.compositor
        .settings
        .draft_ring(*ticket, Some(1_800_000_000));
    wire.deliver_events();

    assert_eq!(wire.client.v5_events, ["draft_ring 43 1800000000"]);
}

#[test]
fn without_alarms_a_draft_is_answered_with_no_ring_at_once() {
    let mut wire = Wire::bind(Product::Bmm101, 5, |_| {});
    wire.settings().query_draft_ring(9, 7, 0, 0);
    wire.deliver_requests();
    wire.deliver_events();

    assert!(wire.compositor.settings.drain_actions().is_empty());
    assert_eq!(wire.client.v5_events, ["draft_ring 9 0"]);
}

#[test]
fn without_alarms_a_request_is_answered_failed_at_once() {
    let mut wire = Wire::bind(Product::Bmm101, 5, |_| {});
    wire.settings().remove_alarm(9, "morning".to_owned());
    wire.deliver_requests();
    wire.deliver_events();

    assert!(wire.compositor.settings.drain_actions().is_empty());
    assert_eq!(wire.client.v5_events, ["alarm_result 9 Value(Failed) None"]);
}

#[test]
fn a_v3_tray_is_sent_the_english_sentence() {
    let client = decline_as_seen_at(3);
    assert_eq!(client.sentences, ["An upgrade is in progress"]);
    assert!(client.reasons.is_empty(), "{:?}", client.reasons);
}

#[test]
fn a_v4_tray_is_sent_the_reason() {
    let client = decline_as_seen_at(4);
    assert_eq!(
        client.reasons,
        [WEnum::Value(DeclineReason::UpgradeInProgress)]
    );
    assert!(client.sentences.is_empty(), "{:?}", client.sentences);
}
