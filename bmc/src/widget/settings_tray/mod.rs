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

//! What the settings tray's alarm and system pages need from bmc, and its alarm requests.

use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, Timelike as _, Utc};
use tracing::{info, warn};

use crate::alarm::{
    AlarmController, AlarmError, AlarmId, AlarmList, AlarmListEntry, AlarmSchedule,
};
use crate::compositor::{
    AlarmDraft, AlarmEdit, AlarmListItem, AlarmNextRing, AlarmOutcome, AlarmTicket, Compositor,
};

/// Send the settings tray the system version and the alarm list,
/// and keep the list current while the program runs.
///
/// The 12- or 24-hour clock and the first day of the week reach it with the widgets' settings.
pub(crate) fn start_settings_tray_feed(
    compositor: &Arc<dyn Compositor>,
    alarms: Option<AlarmController>,
    system_version: Option<String>,
) {
    if let Some(version) = system_version
        && let Err(e) = compositor.broadcast_system_version(version)
    {
        warn!("broadcast_system_version failed: {e}");
    }

    if let Some(alarms) = alarms {
        let compositor = Arc::clone(compositor);
        let mut list_rx = alarms.subscribe_alarm_list();
        list_rx.mark_changed();
        tokio::spawn(async move {
            while list_rx.changed().await.is_ok() {
                let list = list_rx.borrow_and_update().clone();
                send_list(&*compositor, &list);
            }
            info!("alarm list watch closed; settings tray alarm feed exiting");
        });
    }
}

fn send_list(compositor: &dyn Compositor, list: &AlarmList) {
    if let Err(e) = compositor.broadcast_alarms(list.generation, list_items(&list.entries)) {
        warn!("broadcast_alarms failed: {e}");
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

/// Tell the settings tray when its draft would ring.
pub(crate) fn answer_draft_ring(
    compositor: &dyn Compositor,
    alarms: Option<&AlarmController>,
    ticket: AlarmTicket,
    draft: AlarmDraft,
) {
    let ring = alarms
        .zip(parse_schedule(draft.hour, draft.minute, draft.days_mask))
        .and_then(|(alarms, schedule)| alarms.next_ring_of(&schedule))
        .and_then(unix_seconds);
    if let Err(e) = compositor.broadcast_draft_ring(ticket, ring) {
        warn!("broadcast_draft_ring failed: {e}");
    }
}

/// Carry out an alarm change the settings tray asked for and answer it.
///
/// The list goes out ahead of the answer, so a tray told `Ok` already shows the change.
pub(crate) async fn answer_alarm_edit(
    compositor: &dyn Compositor,
    alarms: Option<&AlarmController>,
    ticket: AlarmTicket,
    edit: AlarmEdit,
) {
    let (outcome, id) = if let Some(alarms) = alarms {
        let answer = apply_alarm_edit(alarms, edit).await;
        let list = alarms.subscribe_alarm_list().borrow().clone();
        send_list(compositor, &list);
        answer
    } else {
        warn!(
            ?edit,
            "settings tray asked for an alarm change on a device without alarms"
        );
        (AlarmOutcome::Failed, None)
    };
    if let Err(e) = compositor.broadcast_alarm_result(ticket, outcome, id) {
        warn!("broadcast_alarm_result failed: {e}");
    }
}

async fn apply_alarm_edit(
    alarms: &AlarmController,
    edit: AlarmEdit,
) -> (AlarmOutcome, Option<String>) {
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
                answer(alarms.reschedule(&alarm_id, schedule).await),
                Some(id),
            )
        }
        AlarmEdit::SetEnabled { id, enabled } => {
            let Some(alarm_id) = parse_id(&id) else {
                return (AlarmOutcome::Failed, Some(id));
            };
            (
                answer(alarms.set_enabled(alarm_id, enabled).await),
                Some(id),
            )
        }
        AlarmEdit::Remove { id } => {
            let Some(alarm_id) = parse_id(&id) else {
                return (AlarmOutcome::Failed, Some(id));
            };
            (answer(alarms.remove_alarm(alarm_id).await), Some(id))
        }
    }
}

fn parse_schedule(hour: u32, minute: u32, days_mask: u32) -> Option<AlarmSchedule> {
    AlarmSchedule::from_parts(hour, minute, days_mask)
        .inspect_err(|e| warn!("settings tray sent an invalid alarm schedule: {e}"))
        .ok()
}

fn parse_id(id: &str) -> Option<AlarmId> {
    AlarmId::from_str(id)
        .inspect_err(|e| warn!("settings tray sent an invalid alarm id: {e}"))
        .ok()
}

fn answer(result: Result<(), AlarmError>) -> AlarmOutcome {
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
