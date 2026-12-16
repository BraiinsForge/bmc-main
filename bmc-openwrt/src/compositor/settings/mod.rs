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
//! Tracks the bound `deck_settings_v1` resources (one per overlay client) and the values
//! replayed to each on bind: brightness, volume, night mode, setup-AP SSID and, from version 5,
//! the alarm list, time format, first day of the week and system version.
//! Buffers incoming requests as [`SettingsAction`]s the compositor loop drains and forwards to bmc,
//! and routes bmc's answers about alarms back to the tray that asked.

use std::collections::HashMap;

use ::deck_settings_v1::server::deck_settings_v1::{self, Capability, DeckSettingsV1, Weekday};
use bmc::compositor::{
    AlarmDraft, AlarmEdit, AlarmListItem, AlarmNextRing, AlarmOutcome, AlarmTicket, DeclineReason,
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
    QueryDraftRing {
        ticket: AlarmTicket,
        draft: AlarmDraft,
    },
}

/// Tracks bound settings resources and the values replayed to late binders.
#[derive(Debug)]
pub struct SettingsState {
    pub resources: Vec<DeckSettingsV1>,
    /// The product's capabilities, alarms as the hardware allows them; emitted first on every bind.
    pub caps: Capability,
    pub last_brightness: Option<u8>,
    pub last_volume: Option<u8>,
    pub last_wifi_ap: Option<String>,
    pub last_night_mode: Option<(bool, Option<String>)>,
    pub last_time_system: Option<bool>,
    /// The last alarm list and its generation.
    pub last_alarms: Option<(u64, Vec<AlarmListItem>)>,
    pub last_system_version: Option<String>,
    pub last_first_day_of_week: Option<WeekDay>,
    pub pending_actions: Vec<SettingsAction>,
    /// Alarm requests and questions bmc has not answered yet:
    /// the tray that asked, and the serial it chose.
    awaiting_alarm_answers: HashMap<AlarmTicket, (DeckSettingsV1, u32)>,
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
            last_alarms: None,
            last_system_version: None,
            last_first_day_of_week: None,
            pending_actions: Vec::new(),
            awaiting_alarm_answers: HashMap::new(),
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
        let ticket = self.ticket_for(resource, serial);
        self.pending_actions
            .push(SettingsAction::Alarm { ticket, edit });
    }

    /// Queue a question about a draft's next ring for bmc under a fresh ticket.
    /// Without the alarms capability it is answered here: nothing rings.
    fn query_draft_ring(&mut self, resource: &DeckSettingsV1, serial: u32, draft: AlarmDraft) {
        if !self.caps.contains(Capability::Alarms) {
            tracing::warn!(?draft, "no ring for a draft: no alarms capability");
            resource.draft_ring(serial, 0);
            return;
        }
        let ticket = self.ticket_for(resource, serial);
        self.pending_actions
            .push(SettingsAction::QueryDraftRing { ticket, draft });
    }

    fn ticket_for(&mut self, resource: &DeckSettingsV1, serial: u32) -> AlarmTicket {
        let ticket = AlarmTicket(self.next_alarm_ticket);
        self.next_alarm_ticket += 1;
        self.awaiting_alarm_answers
            .insert(ticket, (resource.clone(), serial));
        ticket
    }

    /// The tray that asked under `ticket` and the serial it chose, if it is still there.
    fn asker(&mut self, ticket: AlarmTicket) -> Option<(DeckSettingsV1, u32)> {
        let Some((resource, serial)) = self.awaiting_alarm_answers.remove(&ticket) else {
            tracing::warn!(
                ?ticket,
                "dropping an answer about alarms nobody is waiting for"
            );
            return None;
        };
        resource.is_alive().then_some((resource, serial))
    }

    /// Tell the tray that asked under `ticket` when its draft would ring.
    pub fn draft_ring(&mut self, ticket: AlarmTicket, ring_utc: Option<u32>) {
        if let Some((resource, serial)) = self.asker(ticket) {
            resource.draft_ring(serial, ring_utc.unwrap_or(0));
        }
    }

    /// Answer the tray that asked under `ticket`, if it is still there.
    pub fn alarm_result(&mut self, ticket: AlarmTicket, outcome: AlarmOutcome, id: Option<String>) {
        let Some((resource, serial)) = self.asker(ticket) else {
            return;
        };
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
    #[expect(clippy::too_many_lines, reason = "request dispatch")]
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
            deck_settings_v1::Request::QueryDraftRing {
                serial,
                hour,
                minute,
                days_mask,
            } => state.settings.query_draft_ring(
                resource,
                serial,
                AlarmDraft {
                    hour,
                    minute,
                    days_mask,
                },
            ),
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
mod tests;
