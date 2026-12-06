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

//! Server state and dispatch for the vendored `deck_settings_v1` protocol.
//!
//! Tracks the bound `deck_settings_v1` resources (one per overlay client), the
//! last effective brightness, volume, night-mode state, and setup-AP SSID
//! (replayed on bind), and buffers incoming requests as [`SettingsAction`]s the
//! compositor loop drains and forwards to bmc. The cached state and request
//! buffer are testable without live Wayland resources.

use std::collections::HashMap;

use ::deck_settings_v1::server::deck_settings_v1::{self, Capability, DeckSettingsV1, Weekday};
use bmc::compositor::{
    AlarmEdit, AlarmListItem, AlarmNextRing, AlarmOutcome, AlarmTicket, DeclineReason,
};
use bmc_platform::{HardwareCapabilities, HardwareProfile, Product};
use bmc_shared_time::time::WeekDay;
use bmc_widget_protocol::SettingUpdate;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::state::CompositorState;
use super::wire_text::wire_text;

/// A control request from the overlay, drained by the compositor loop and
/// forwarded to bmc through the widget action channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsAction {
    SetBrightness(u8),
    SetVolume(u8),
    ToggleNightMode,
    Restart,
    ReconfigureWifi,
    Alarm {
        ticket: AlarmTicket,
        edit: AlarmEdit,
    },
}

/// Tracks bound settings resources and the values replayed to late binders.
#[derive(Debug)]
pub struct SettingsState {
    pub resources: Vec<DeckSettingsV1>,
    /// Static per-product capability set, emitted first on every bind.
    pub caps: Capability,
    pub last_brightness: Option<u8>,
    pub last_volume: Option<u8>,
    pub last_wifi_ap: Option<String>,
    pub last_night_mode: Option<(bool, Option<String>)>,
    pub last_time_system: Option<bool>,
    pub last_utc_offset: Option<i32>,
    /// The last alarm list and its generation.
    pub last_alarms: Option<(u64, Vec<AlarmListItem>)>,
    pub last_system_version: Option<String>,
    pub last_first_day_of_week: Option<WeekDay>,
    pub pending_actions: Vec<SettingsAction>,
    /// Alarm requests bmc has not answered yet: the tray that asked, and the serial it chose.
    awaiting_alarm_results: HashMap<AlarmTicket, (DeckSettingsV1, u32)>,
    next_alarm_ticket: u64,
}

/// The wl_seat-style capability set for a hardware product.
/// Sound comes from the hardware profile; WiFi setup matches the tray's mac80211-only gate
/// (the BMM boards drive their ESP32 AP through a separate firmware path).
pub fn caps_for_profile(
    profile: &HardwareProfile,
    hardware_capabilities: &HardwareCapabilities,
) -> Capability {
    let mut caps = match profile.product {
        Product::Bmc100 | Product::Bfm100 => Capability::Brightness | Capability::WifiSetup,
        Product::Bmm100 | Product::Bmm101 => Capability::Brightness,
    };
    caps.set(Capability::Sound, hardware_capabilities.sound_supported);
    caps.set(Capability::Alarms, hardware_capabilities.alarm_supported);
    caps
}

fn emit_alarms(resource: &DeckSettingsV1, alarms: &[AlarmListItem]) {
    resource.alarms_begin();
    for alarm in alarms {
        let AlarmNextRing {
            utc_seconds,
            weekday,
            snoozed,
        } = alarm.next_ring.unwrap_or(AlarmNextRing {
            utc_seconds: 0,
            weekday: 0,
            snoozed: false,
        });
        resource.alarm(
            wire_text(alarm.id.as_str()),
            alarm.hour,
            alarm.minute,
            alarm.days_mask,
            u32::from(alarm.enabled),
            utc_seconds,
            weekday,
            u32::from(snoozed),
        );
    }
    resource.alarms_done();
}

/// `caps` less the bits a client bound at `version` does not know. A client that cannot ask
/// for alarms is not told the device has them.
fn caps_known_at(caps: Capability, version: u32) -> Capability {
    let mut known = caps;
    if version < deck_settings_v1::REQ_ADD_ALARM_SINCE {
        known.remove(Capability::Alarms);
    }
    known
}

fn weekday(day: WeekDay) -> Weekday {
    match day {
        WeekDay::Monday => Weekday::Monday,
        WeekDay::Tuesday => Weekday::Tuesday,
        WeekDay::Wednesday => Weekday::Wednesday,
        WeekDay::Thursday => Weekday::Thursday,
        WeekDay::Friday => Weekday::Friday,
        WeekDay::Saturday => Weekday::Saturday,
        WeekDay::Sunday => Weekday::Sunday,
    }
}

impl SettingsState {
    pub fn new(caps: Capability) -> Self {
        Self {
            resources: Vec::new(),
            caps,
            last_brightness: None,
            last_volume: None,
            last_wifi_ap: None,
            last_night_mode: None,
            last_time_system: None,
            last_utc_offset: None,
            last_alarms: None,
            last_system_version: None,
            last_first_day_of_week: None,
            pending_actions: Vec::new(),
            awaiting_alarm_results: HashMap::new(),
            next_alarm_ticket: 0,
        }
    }

    /// The live resources bound at a version that knows an event added in `since`.
    fn resources_since(&self, since: u32) -> impl Iterator<Item = &DeckSettingsV1> {
        self.resources.iter().filter(move |r| r.version() >= since)
    }

    /// Record whether the device shows a 24-hour clock and emit it to every resource that knows the event.
    pub fn set_time_system(&mut self, hour24: bool) {
        self.last_time_system = Some(hour24);
        self.prune();
        for r in self.resources_since(deck_settings_v1::EVT_TIME_SYSTEM_SINCE) {
            r.time_system(u32::from(hour24));
        }
    }

    /// Record the weekday the user's week starts on and emit it to every resource that knows the event.
    pub fn set_first_day_of_week(&mut self, day: WeekDay) {
        self.last_first_day_of_week = Some(day);
        self.prune();
        for r in self.resources_since(deck_settings_v1::EVT_FIRST_DAY_OF_WEEK_SINCE) {
            r.first_day_of_week(weekday(day));
        }
    }

    /// Take the settings tray's share of a setting bmc broadcasts to the widgets:
    /// the 12- or 24-hour clock and the week's first day.
    pub fn on_setting(&mut self, setting: &SettingUpdate) {
        match setting {
            SettingUpdate::TimeFormat(format) => self.set_time_system(format.is_24()),
            SettingUpdate::FirstDayOfWeek(day) => self.set_first_day_of_week(*day),
            SettingUpdate::Timezone(_)
            | SettingUpdate::NightMode(_)
            | SettingUpdate::DateFormat(_)
            | SettingUpdate::NumberFormat(_)
            | SettingUpdate::TemperatureUnit(_)
            | SettingUpdate::UnitSystem(_)
            | SettingUpdate::NextAlarm(_)
            | SettingUpdate::Language(_)
            | SettingUpdate::Languages(_) => {}
        }
    }

    /// Record the clock's offset from UTC and emit it to every live v5 resource.
    pub fn set_utc_offset(&mut self, seconds: i32) {
        self.last_utc_offset = Some(seconds);
        self.prune();
        for r in self.resources_since(deck_settings_v1::EVT_UTC_OFFSET_SINCE) {
            r.utc_offset(seconds);
        }
    }

    /// Record the alarm list and emit it to every live v5 resource, unless it is not newer.
    /// bmc sends lists from two tasks, so an older one can arrive last.
    pub fn set_alarms(&mut self, generation: u64, alarms: Vec<AlarmListItem>) {
        if !self.caps.contains(Capability::Alarms)
            || self
                .last_alarms
                .as_ref()
                .is_some_and(|(last, _)| *last >= generation)
        {
            return;
        }
        self.prune();
        for r in self.resources_since(deck_settings_v1::EVT_ALARMS_BEGIN_SINCE) {
            emit_alarms(r, &alarms);
        }
        self.last_alarms = Some((generation, alarms));
    }

    /// Record the system version and emit it to every resource that knows the event.
    pub fn set_system_version(&mut self, version: String) {
        self.prune();
        for r in self.resources_since(deck_settings_v1::EVT_SYSTEM_VERSION_SINCE) {
            r.system_version(wire_text(version.as_str()));
        }
        self.last_system_version = Some(version);
    }

    /// Queue an alarm request for bmc under a fresh ticket.
    /// Without the alarms capability it is answered here, as failed.
    fn request_alarm(&mut self, resource: &DeckSettingsV1, serial: u32, edit: AlarmEdit) {
        if !self.caps.contains(Capability::Alarms) {
            tracing::warn!(?edit, "refusing an alarm request: no alarms capability");
            resource.alarm_result(serial, deck_settings_v1::AlarmOutcome::Failed, None);
            return;
        }
        let ticket = AlarmTicket(self.next_alarm_ticket);
        self.next_alarm_ticket += 1;
        self.awaiting_alarm_results
            .insert(ticket, (resource.clone(), serial));
        self.pending_actions
            .push(SettingsAction::Alarm { ticket, edit });
    }

    /// Answer the tray that asked under `ticket`, if it is still there.
    pub fn alarm_result(&mut self, ticket: AlarmTicket, outcome: AlarmOutcome, id: Option<String>) {
        let Some((resource, serial)) = self.awaiting_alarm_results.remove(&ticket) else {
            tracing::warn!(
                ?ticket,
                "dropping an answer to an alarm request nobody is waiting for"
            );
            return;
        };
        if !resource.is_alive() {
            return;
        }
        let outcome = match outcome {
            AlarmOutcome::Ok => deck_settings_v1::AlarmOutcome::Ok,
            AlarmOutcome::NotFound => deck_settings_v1::AlarmOutcome::NotFound,
            AlarmOutcome::Failed => deck_settings_v1::AlarmOutcome::Failed,
            AlarmOutcome::NotSaved => deck_settings_v1::AlarmOutcome::NotSaved,
            AlarmOutcome::NotScheduled => deck_settings_v1::AlarmOutcome::NotScheduled,
        };
        resource.alarm_result(serial, outcome, id);
    }

    /// Drop dead resources. Pure over the resource list. The disconnect
    /// backstop: a client that vanishes without a `destroy` is reaped here on
    /// the next emit.
    pub fn prune(&mut self) {
        self.resources.retain(Resource::is_alive);
    }

    /// Remove a session by resource identity, on its `destroy` request. Mirrors
    /// `screen_edge.rs` rather than depending on `is_alive` during the
    /// destructor.
    pub fn remove(&mut self, resource: &DeckSettingsV1) {
        self.resources.retain(|r| r != resource);
    }

    pub fn drain_actions(&mut self) -> Vec<SettingsAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Record the effective brightness and emit it to every live resource.
    pub fn set_brightness(&mut self, value: u8) {
        self.last_brightness = Some(value);
        self.prune();
        for r in &self.resources {
            r.brightness(u32::from(value));
        }
    }

    /// Record the setup-AP SSID (`None` = inactive) and emit it; an inactive
    /// state is sent as the empty string.
    pub fn set_wifi_ap(&mut self, ssid: Option<String>) {
        self.last_wifi_ap.clone_from(&ssid);
        self.prune();
        let s = wire_text(ssid.unwrap_or_default());
        for r in &self.resources {
            r.wifi_ap(s.clone());
        }
    }

    /// Record the effective volume and emit it to every live v2 resource with
    /// the sound capability; on non-sound platforms the emit dies here so bmc
    /// stays platform-agnostic.
    pub fn set_volume(&mut self, value: u8) {
        if !self.caps.contains(Capability::Sound) {
            return;
        }
        self.last_volume = Some(value);
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            r.volume(u32::from(value));
        }
    }

    /// Record the night-mode state and emit it to every live v2 resource.
    pub fn set_night_mode(&mut self, active: bool, until: Option<String>) {
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            r.night_mode(u32::from(active), until.clone().map(wire_text));
        }
        self.last_night_mode = Some((active, until));
    }

    /// One-shot decline notification: no cache, no bind replay.
    pub fn restart_declined(&mut self, reason: DeclineReason) {
        let reason = match reason {
            DeclineReason::UpgradeInProgress => deck_settings_v1::DeclineReason::UpgradeInProgress,
            DeclineReason::RestartFailed => deck_settings_v1::DeclineReason::RestartFailed,
        };
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            if r.version() >= deck_settings_v1::EVT_RESTART_DECLINED_REASON_SINCE {
                r.restart_declined_reason(reason);
            } else {
                r.restart_declined(wire_text(reason.english()));
            }
        }
    }

    /// Emit the preemption state to every live v3 resource: `true` while a
    /// modal full-screen overlay (alarm, startup) is covering the scene. The
    /// tray retracts on `true`. Edge-driven by the loop (see
    /// `CompositorState::modal_overlay_active`); no cache, no bind replay.
    pub fn set_preempted(&mut self, active: bool) {
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 3) {
            r.preempted(u32::from(active));
        }
    }
}

impl GlobalDispatch<DeckSettingsV1, ()> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckSettingsV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        // Capabilities go out first, before any value replay, so the overlay
        // can gate its controls before rendering. Replay current values so a
        // late binder learns the state immediately. Only emit brightness and
        // volume once bmc has reported a real value — emitting 0 on a cold
        // cache would snap the slider to minimum until the first broadcast.
        // wifi_ap empty-on-unknown is fine: empty legitimately means "setup
        // inactive".
        if resource.version() >= 2 {
            resource.capabilities(caps_known_at(state.settings.caps, resource.version()));
        }
        if let Some(b) = state.settings.last_brightness {
            resource.brightness(u32::from(b));
        }
        if resource.version() >= 2 {
            if state.settings.caps.contains(Capability::Sound)
                && let Some(v) = state.settings.last_volume
            {
                resource.volume(u32::from(v));
            }
            if let Some((active, until)) = state.settings.last_night_mode.clone() {
                resource.night_mode(u32::from(active), until.map(wire_text));
            }
        }
        resource.wifi_ap(wire_text(
            state.settings.last_wifi_ap.clone().unwrap_or_default(),
        ));
        let settings = &state.settings;
        let knows = |since| resource.version() >= since;
        if let Some(hour24) = settings.last_time_system
            && knows(deck_settings_v1::EVT_TIME_SYSTEM_SINCE)
        {
            resource.time_system(u32::from(hour24));
        }
        if let Some(seconds) = settings.last_utc_offset
            && knows(deck_settings_v1::EVT_UTC_OFFSET_SINCE)
        {
            resource.utc_offset(seconds);
        }
        if let Some((_, alarms)) = &settings.last_alarms
            && knows(deck_settings_v1::EVT_ALARMS_BEGIN_SINCE)
        {
            emit_alarms(&resource, alarms);
        }
        if let Some(version) = &settings.last_system_version
            && knows(deck_settings_v1::EVT_SYSTEM_VERSION_SINCE)
        {
            resource.system_version(wire_text(version.as_str()));
        }
        if let Some(day) = settings.last_first_day_of_week
            && knows(deck_settings_v1::EVT_FIRST_DAY_OF_WEEK_SINCE)
        {
            resource.first_day_of_week(weekday(day));
        }
        state.settings.resources.push(resource);
    }
}

impl Dispatch<DeckSettingsV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckSettingsV1,
        request: deck_settings_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            deck_settings_v1::Request::SetBrightness { value } => {
                if !state.settings.caps.contains(Capability::Brightness) {
                    tracing::warn!("ignoring set_brightness: no brightness capability");
                    return;
                }
                let clamped = u8::try_from(value.min(100))
                    .expect("BUG: value.min(100) is in 0..=100, which fits u8");
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::SetBrightness(clamped));
            }
            deck_settings_v1::Request::SetVolume { value } => {
                if !state.settings.caps.contains(Capability::Sound) {
                    tracing::warn!("ignoring set_volume: no sound capability");
                    return;
                }
                let clamped = u8::try_from(value.min(100))
                    .expect("BUG: value.min(100) is in 0..=100, which fits u8");
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::SetVolume(clamped));
            }
            deck_settings_v1::Request::ToggleNightMode => {
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::ToggleNightMode);
            }
            deck_settings_v1::Request::Restart => {
                state.settings.pending_actions.push(SettingsAction::Restart);
            }
            deck_settings_v1::Request::ReconfigureWifi => {
                if !state.settings.caps.contains(Capability::WifiSetup) {
                    tracing::warn!("ignoring reconfigure_wifi: no wifi_setup capability");
                    return;
                }
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::ReconfigureWifi);
            }
            deck_settings_v1::Request::AddAlarm {
                serial,
                hour,
                minute,
                days_mask,
            } => state.settings.request_alarm(
                resource,
                serial,
                AlarmEdit::Add {
                    hour,
                    minute,
                    days_mask,
                },
            ),
            deck_settings_v1::Request::EditAlarm {
                serial,
                id,
                hour,
                minute,
                days_mask,
            } => state.settings.request_alarm(
                resource,
                serial,
                AlarmEdit::Reschedule {
                    id,
                    hour,
                    minute,
                    days_mask,
                },
            ),
            deck_settings_v1::Request::SetAlarmEnabled {
                serial,
                id,
                enabled,
            } => state.settings.request_alarm(
                resource,
                serial,
                AlarmEdit::SetEnabled {
                    id,
                    enabled: enabled != 0,
                },
            ),
            deck_settings_v1::Request::RemoveAlarm { serial, id } => {
                state
                    .settings
                    .request_alarm(resource, serial, AlarmEdit::Remove { id });
            }
            deck_settings_v1::Request::Destroy => {
                // Remove this session by resource identity, mirroring
                // screen_edge.rs — do not rely on `is_alive` timing during the
                // destructor (the spec requires the session drop on destroy).
                state.settings.remove(resource);
            }
            other => tracing::warn!("Unknown deck_settings_v1 request: {other:?}"),
        }
    }
}

/// Advertise the `deck_settings_v1` global.
pub fn create_global(display: &DisplayHandle) {
    display.create_global::<CompositorState, DeckSettingsV1, ()>(
        DeckSettingsV1::interface().version,
        (),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps_for_product(product: Product) -> Capability {
        let profile = HardwareProfile::for_product(product);
        caps_for_profile(&profile, &profile.capabilities())
    }

    // Note: the request clamp, `remove`-by-identity, and event fan-out all need
    // live Wayland resources, so they are exercised by the on-device path, not
    // faked here (a unit test that re-implements the clamp can never fail). The
    // two tests below cover the genuinely pure surface.

    #[test]
    fn a_client_too_old_to_ask_for_alarms_is_not_told_of_them() {
        let caps = Capability::Brightness | Capability::Alarms;
        assert_eq!(
            (caps_known_at(caps, 4), caps_known_at(caps, 5)),
            (Capability::Brightness, caps)
        );
    }

    #[test]
    fn caches_last_values_for_late_bind() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        // set_* without resources just records (fan-out is a no-op).
        s.set_brightness(42);
        s.set_wifi_ap(Some("Deck setup".to_owned()));
        assert_eq!(s.last_brightness, Some(42));
        assert_eq!(s.last_wifi_ap.as_deref(), Some("Deck setup"));
        s.set_wifi_ap(None);
        assert_eq!(s.last_wifi_ap, None);
    }

    #[test]
    fn drain_actions_empties_the_buffer() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        s.pending_actions.push(SettingsAction::ReconfigureWifi);
        assert_eq!(s.drain_actions(), vec![SettingsAction::ReconfigureWifi]);
        assert!(s.drain_actions().is_empty());
    }

    #[test]
    fn caches_volume_and_night_mode_for_late_bind() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        s.set_volume(35);
        s.set_night_mode(true, Some("06:30".to_owned()));
        assert_eq!(s.last_volume, Some(35));
        assert_eq!(s.last_night_mode, Some((true, Some("06:30".to_owned()))));
    }

    #[test]
    fn does_not_cache_volume_without_sound_capability() {
        let mut s = SettingsState::new(caps_for_product(Product::Bfm100));
        s.set_volume(35);
        assert_eq!(s.last_volume, None);
    }

    // restart_declined is one-shot: bind replays exactly the caches below, so
    // proving they all stay empty proves a late binder never sees a decline.
    #[test]
    fn restart_declined_populates_no_replay_cache() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        s.restart_declined(DeclineReason::UpgradeInProgress);
        assert_eq!(s.last_brightness, None);
        assert_eq!(s.last_volume, None);
        assert_eq!(s.last_wifi_ap, None);
        assert_eq!(s.last_night_mode, None);
    }

    #[test]
    fn caps_match_product_gates() {
        let all = caps_for_product(Product::Bmc100);
        assert!(all.contains(Capability::Brightness));
        assert!(all.contains(Capability::Sound));
        assert!(all.contains(Capability::WifiSetup));
        assert!(all.contains(Capability::Alarms));

        let bfm = caps_for_product(Product::Bfm100);
        assert!(bfm.contains(Capability::Brightness));
        assert!(!bfm.contains(Capability::Sound));
        assert!(bfm.contains(Capability::WifiSetup));
        assert!(!bfm.contains(Capability::Alarms));

        for p in [Product::Bmm100, Product::Bmm101] {
            let bmm = caps_for_product(p);
            assert!(bmm.contains(Capability::Brightness));
            assert!(!bmm.contains(Capability::Sound));
            assert!(!bmm.contains(Capability::WifiSetup));
            assert!(!bmm.contains(Capability::Alarms));
        }
    }
}

/// Drives a real in-process Wayland client/server pair
/// so a declined restart is checked as each tray sees it:
/// a v3 bind is sent the English sentence, a v4 bind the reason as a kind.
#[cfg(test)]
mod bind_wire_test {
    use std::io::ErrorKind;
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use ::deck_settings_v1::client::deck_settings_v1::{self as client_api, DeclineReason};
    use bmc::compositor::{
        AlarmEdit, AlarmListItem, AlarmNextRing, AlarmOutcome, DeclineReason as BmcDeclineReason,
    };
    use bmc_platform::{HardwareProfile, Product};
    use bmc_shared_time::time::{TimeSystem, WeekDay};
    use bmc_widget_protocol::SettingUpdate;
    use smithay::reexports::wayland_server::Display;
    use wayland_client::backend::WaylandError;
    use wayland_client::protocol::wl_registry;
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};

    use super::SettingsAction;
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
                client_api::Event::UtcOffset { seconds } => {
                    state.v5_events.push(format!("utc_offset {seconds}"));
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
        settings.set_utc_offset(3600);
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
                "utc_offset 3600",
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
}
