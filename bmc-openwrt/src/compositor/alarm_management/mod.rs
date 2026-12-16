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
//! Server state and dispatch for `deck_alarm_management_v1`.
//!
//! Keeps the alarm list bmc sent last, to replay it on bind,
//! buffers the overlay's requests as [`AlarmManagementCommand`]s,
//! and holds who asked until bmc answers.

use std::collections::HashMap;

use ::deck_alarm_management_v1::server::deck_alarm_management_v1::{
    self, AlarmOutcome as WireOutcome, Days, DeckAlarmManagementV1, RingKind as WireRingKind,
    Weekday as WireWeekday,
};
use bmc::compositor::{
    AlarmDraft, AlarmEdit, AlarmListItem, AlarmManagementCommand, AlarmNextRing, AlarmOutcome,
    AlarmTicket, RingKind,
};
use bmc_platform::HardwareProfile;
use bmc_shared_time::time::WeekDay;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::state::CompositorState;
use super::wire_text::wire_text;

/// Who sent a request bmc has not answered yet, and the serial they chose for it.
#[derive(Debug)]
struct Asker {
    resource: DeckAlarmManagementV1,
    serial: u32,
}

#[derive(Debug, Default)]
pub struct AlarmManagementState {
    resources: Vec<DeckAlarmManagementV1>,
    /// `None` until bmc sends the first list.
    alarms: Option<Vec<AlarmListItem>>,
    pub pending_commands: Vec<AlarmManagementCommand>,
    askers: HashMap<AlarmTicket, Asker>,
    next_ticket: u64,
}

impl AlarmManagementState {
    /// Record the alarm list and send it to every client.
    pub fn set_alarms(&mut self, alarms: Vec<AlarmListItem>) {
        // A client that vanishes without a `destroy` is reaped on the next list.
        self.resources.retain(Resource::is_alive);
        for resource in &self.resources {
            send_alarms(resource, &alarms);
        }
        self.alarms = Some(alarms);
    }

    /// Answer the edit `ticket` names, if the client that asked is still there.
    pub fn alarm_result(&mut self, ticket: AlarmTicket, outcome: AlarmOutcome, id: Option<String>) {
        if let Some(Asker { resource, serial }) = self.take_asker(ticket) {
            resource.alarm_result(serial, wire_outcome(outcome), id.map(wire_text));
        }
    }

    /// Answer the question `ticket` names, if the client that asked is still there.
    pub fn draft_ring(&mut self, ticket: AlarmTicket, ring_utc: Option<u32>) {
        if let Some(Asker { resource, serial }) = self.take_asker(ticket) {
            resource.draft_ring(serial, ring_utc.unwrap_or(0));
        }
    }

    pub fn drain_commands(&mut self) -> Vec<AlarmManagementCommand> {
        std::mem::take(&mut self.pending_commands)
    }

    /// Answer a command bmc never received, so its overlay is not left waiting.
    pub fn refuse_undelivered(&mut self, command: &AlarmManagementCommand) {
        match command {
            AlarmManagementCommand::Edit { ticket, edit } => {
                let id = edit.id().map(str::to_owned);
                self.alarm_result(*ticket, AlarmOutcome::Failed, id);
            }
            AlarmManagementCommand::QueryDraftRing { ticket, .. } => {
                self.draft_ring(*ticket, None);
            }
        }
    }

    fn edit(&mut self, resource: &DeckAlarmManagementV1, serial: u32, edit: AlarmEdit) {
        let ticket = self.hold_asker(resource, serial);
        self.pending_commands
            .push(AlarmManagementCommand::Edit { ticket, edit });
    }

    fn query_draft_ring(
        &mut self,
        resource: &DeckAlarmManagementV1,
        serial: u32,
        draft: AlarmDraft,
    ) {
        let ticket = self.hold_asker(resource, serial);
        self.pending_commands
            .push(AlarmManagementCommand::QueryDraftRing { ticket, draft });
    }

    fn hold_asker(&mut self, resource: &DeckAlarmManagementV1, serial: u32) -> AlarmTicket {
        let ticket = AlarmTicket(self.next_ticket);
        self.next_ticket += 1;
        let asker = Asker {
            resource: resource.clone(),
            serial,
        };
        self.askers.insert(ticket, asker);
        ticket
    }

    fn take_asker(&mut self, ticket: AlarmTicket) -> Option<Asker> {
        let asker = self.askers.remove(&ticket);
        if asker.is_none() {
            tracing::warn!(
                ?ticket,
                "dropping an answer about alarms nobody is waiting for"
            );
        }
        asker.filter(|asker| asker.resource.is_alive())
    }
}

fn send_alarms(resource: &DeckAlarmManagementV1, alarms: &[AlarmListItem]) {
    resource.alarms_begin();
    for alarm in alarms {
        let (utc_seconds, weekday, kind) = match alarm.next_ring {
            Some(AlarmNextRing {
                utc_seconds,
                weekday,
                kind,
            }) => (utc_seconds, wire_weekday(weekday), wire_ring_kind(kind)),
            None => (0, WireWeekday::None, WireRingKind::Scheduled),
        };
        resource.alarm(
            wire_text(alarm.id.as_str()),
            alarm.hour,
            alarm.minute,
            Days::from_bits_retain(alarm.days_mask),
            u32::from(alarm.enabled),
            utc_seconds,
            weekday,
            kind,
        );
    }
    resource.alarms_done();
}

fn wire_weekday(weekday: WeekDay) -> WireWeekday {
    match weekday {
        WeekDay::Monday => WireWeekday::Monday,
        WeekDay::Tuesday => WireWeekday::Tuesday,
        WeekDay::Wednesday => WireWeekday::Wednesday,
        WeekDay::Thursday => WireWeekday::Thursday,
        WeekDay::Friday => WireWeekday::Friday,
        WeekDay::Saturday => WireWeekday::Saturday,
        WeekDay::Sunday => WireWeekday::Sunday,
    }
}

fn wire_ring_kind(kind: RingKind) -> WireRingKind {
    match kind {
        RingKind::Scheduled => WireRingKind::Scheduled,
        RingKind::Snoozed => WireRingKind::Snoozed,
    }
}

/// The request's days as bmc's mask; bits past Sunday are kept, for bmc to refuse.
fn days_mask(days: WEnum<Days>) -> u32 {
    match days {
        WEnum::Value(days) => days.bits(),
        WEnum::Unknown(bits) => bits,
    }
}

fn wire_outcome(outcome: AlarmOutcome) -> WireOutcome {
    match outcome {
        AlarmOutcome::Ok => WireOutcome::Ok,
        AlarmOutcome::NotFound => WireOutcome::NotFound,
        AlarmOutcome::Failed => WireOutcome::Failed,
        AlarmOutcome::NotSaved => WireOutcome::NotSaved,
        AlarmOutcome::NotScheduled => WireOutcome::NotScheduled,
    }
}

impl GlobalDispatch<DeckAlarmManagementV1, ()> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckAlarmManagementV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        if let Some(alarms) = &state.alarm_management.alarms {
            send_alarms(&resource, alarms);
        }
        state.alarm_management.resources.push(resource);
    }
}

impl Dispatch<DeckAlarmManagementV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckAlarmManagementV1,
        request: deck_alarm_management_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use deck_alarm_management_v1::Request;
        let alarms = &mut state.alarm_management;
        match request {
            Request::AddAlarm {
                serial,
                hour,
                minute,
                days,
            } => {
                let draft = AlarmDraft {
                    hour,
                    minute,
                    days_mask: days_mask(days),
                };
                alarms.edit(resource, serial, AlarmEdit::Add(draft));
            }
            Request::EditAlarm {
                serial,
                id,
                hour,
                minute,
                days,
            } => {
                let draft = AlarmDraft {
                    hour,
                    minute,
                    days_mask: days_mask(days),
                };
                alarms.edit(resource, serial, AlarmEdit::Reschedule { id, draft });
            }
            Request::SetAlarmEnabled {
                serial,
                id,
                enabled,
            } => {
                let enabled = enabled != 0;
                alarms.edit(resource, serial, AlarmEdit::SetEnabled { id, enabled });
            }
            Request::RemoveAlarm { serial, id } => {
                alarms.edit(resource, serial, AlarmEdit::Remove { id });
            }
            Request::QueryDraftRing {
                serial,
                hour,
                minute,
                days,
            } => {
                let draft = AlarmDraft {
                    hour,
                    minute,
                    days_mask: days_mask(days),
                };
                alarms.query_draft_ring(resource, serial, draft);
            }
            Request::Destroy => alarms.resources.retain(|r| r != resource),
            other => tracing::warn!("Unknown deck_alarm_management_v1 request: {other:?}"),
        }
    }
}

/// Advertise the `deck_alarm_management_v1` global where the product has alarms,
/// so a client that binds it knows they can be managed here.
pub fn create_global(display: &DisplayHandle, profile: &HardwareProfile) {
    if profile.capabilities().alarm_supported {
        display.create_global::<CompositorState, DeckAlarmManagementV1, ()>(
            DeckAlarmManagementV1::interface().version,
            (),
        );
    }
}

#[cfg(test)]
mod tests;
