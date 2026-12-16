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

//! Lists the alarms to the overlay that manages them, and carries out the changes it asks for.
//!
//! The overlay speaks `deck_alarm_management_v1`; the compositor relays it as [`AlarmManagementCommand`]s.

use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, Timelike as _, Utc};
use tokio::sync::watch;
use tracing::{info, warn};

use crate::alarm::{AlarmController, AlarmError, AlarmId, AlarmListEntry, AlarmSchedule};
use crate::compositor::{
    AlarmDraft, AlarmEdit, AlarmListItem, AlarmManagementCommand, AlarmNextRing, AlarmOutcome,
    Compositor,
};

/// Send the alarm list now and after every change, and answer the overlay's requests.
pub(crate) fn spawn_alarm_management(compositor: Arc<dyn Compositor>, alarms: AlarmController) {
    let mut commands = compositor.alarm_management_receiver();
    let mut list = alarms.subscribe_alarm_list();
    list.mark_changed();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                Ok(()) = list.changed() => send_list(&*compositor, &mut list),
                Some(command) = commands.recv() => {
                    answer(&*compositor, &alarms, &mut list, command).await;
                }
                else => break,
            }
        }
        info!("alarm list and requests closed; alarm management exiting");
    });
}

fn send_list(compositor: &dyn Compositor, list: &mut watch::Receiver<Vec<AlarmListEntry>>) {
    let items = list_items(&list.borrow_and_update());
    if let Err(e) = compositor.broadcast_alarms(items) {
        warn!("broadcast_alarms failed: {e}");
    }
}

/// Carry out what the overlay asked for and answer it.
///
/// A changed list goes out ahead of the answer, so an overlay told `Ok` already shows the change.
async fn answer(
    compositor: &dyn Compositor,
    alarms: &AlarmController,
    list: &mut watch::Receiver<Vec<AlarmListEntry>>,
    command: AlarmManagementCommand,
) {
    match command {
        AlarmManagementCommand::Edit { ticket, edit } => {
            let (outcome, id) = apply_edit(alarms, edit).await;
            if list.has_changed().unwrap_or(false) {
                send_list(compositor, list);
            }
            if let Err(e) = compositor.broadcast_alarm_result(ticket, outcome, id) {
                warn!("broadcast_alarm_result failed: {e}");
            }
        }
        AlarmManagementCommand::QueryDraftRing { ticket, draft } => {
            if let Err(e) = compositor.broadcast_draft_ring(ticket, draft_ring(alarms, draft)) {
                warn!("broadcast_draft_ring failed: {e}");
            }
        }
    }
}

fn list_items(entries: &[AlarmListEntry]) -> Vec<AlarmListItem> {
    entries
        .iter()
        .map(|entry| AlarmListItem {
            id: entry.id.to_string(),
            hour: entry.schedule.time.hour(),
            minute: entry.schedule.time.minute(),
            days_mask: AlarmSchedule::days_mask(&entry.schedule.repeat),
            enabled: entry.enabled,
            next_ring: entry.next_ring.and_then(|ring| {
                Some(AlarmNextRing {
                    utc_seconds: unix_seconds(ring.at)?,
                    weekday: ring.local_weekday as u32,
                    snoozed: ring.snoozed,
                })
            }),
        })
        .collect()
}

/// The protocol's `uint` instant, `None` past what it holds.
fn unix_seconds(at: DateTime<Utc>) -> Option<u32> {
    u32::try_from(at.timestamp()).ok()
}

fn draft_ring(alarms: &AlarmController, draft: AlarmDraft) -> Option<u32> {
    let schedule = parse_schedule(draft.hour, draft.minute, draft.days_mask)?;
    alarms.next_ring_of(&schedule).and_then(unix_seconds)
}

async fn apply_edit(alarms: &AlarmController, edit: AlarmEdit) -> (AlarmOutcome, Option<String>) {
    match edit {
        AlarmEdit::Add {
            hour,
            minute,
            days_mask,
        } => {
            let Some(schedule) = parse_schedule(hour, minute, days_mask) else {
                return (AlarmOutcome::Failed, None);
            };
            match alarms.add_new(schedule).await {
                Ok(id) => (AlarmOutcome::Ok, Some(id.to_string())),
                Err(e) => (outcome_of(&e), None),
            }
        }
        AlarmEdit::Reschedule {
            id,
            hour,
            minute,
            days_mask,
        } => {
            let (Some(alarm_id), Some(schedule)) =
                (parse_id(&id), parse_schedule(hour, minute, days_mask))
            else {
                return (AlarmOutcome::Failed, Some(id));
            };
            (
                outcome(alarms.reschedule(&alarm_id, schedule).await),
                Some(id),
            )
        }
        AlarmEdit::SetEnabled { id, enabled } => {
            let Some(alarm_id) = parse_id(&id) else {
                return (AlarmOutcome::Failed, Some(id));
            };
            (
                outcome(alarms.set_enabled(alarm_id, enabled).await),
                Some(id),
            )
        }
        AlarmEdit::Remove { id } => {
            let Some(alarm_id) = parse_id(&id) else {
                return (AlarmOutcome::Failed, Some(id));
            };
            (outcome(alarms.remove_alarm(alarm_id).await), Some(id))
        }
    }
}

fn parse_schedule(hour: u32, minute: u32, days_mask: u32) -> Option<AlarmSchedule> {
    AlarmSchedule::from_parts(hour, minute, days_mask)
        .inspect_err(|e| warn!("an overlay sent an invalid alarm schedule: {e}"))
        .ok()
}

fn parse_id(id: &str) -> Option<AlarmId> {
    AlarmId::from_str(id)
        .inspect_err(|e| warn!("an overlay sent an invalid alarm id: {e}"))
        .ok()
}

fn outcome(result: Result<(), AlarmError>) -> AlarmOutcome {
    match result {
        Ok(()) => AlarmOutcome::Ok,
        Err(e) => outcome_of(&e),
    }
}

fn outcome_of(error: &AlarmError) -> AlarmOutcome {
    match error {
        AlarmError::NotFound => AlarmOutcome::NotFound,
        AlarmError::SyncToStorage => AlarmOutcome::NotSaved,
        AlarmError::ScheduleAlarm | AlarmError::RemoveAlarm => AlarmOutcome::NotScheduled,
    }
}

#[cfg(test)]
mod tests;
