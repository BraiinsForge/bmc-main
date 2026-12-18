// Copyright (C) 2025  Braiins Systems s.r.o.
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

use std::{
    collections::{BTreeSet, HashMap},
    fmt::{Display, Formatter},
    ops::{Deref, DerefMut},
    pin::Pin,
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use anyhow::anyhow;
use bmc_scheduler::{
    Cron, JobScheduler,
    scheduler::{JobConfig, Schedule, Task},
};
use bmc_shared_time::time::Timezone;
use bmc_shared_time::time::WeekDay;
use bmc_widget_protocol::NextAlarm;
use chrono::{DateTime, Datelike, NaiveTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::{
    sync::{
        Mutex, RwLock,
        broadcast::{self},
        mpsc,
    },
    task::JoinHandle,
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::{
    compositor::{AlarmDraft, RingKind},
    config::ConfigHandle,
    sound::{SoundController, Sounds},
};

const CHANNEL_CAPACITY: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash)]
#[serde(transparent)]
pub struct AlarmId(String);

impl AlarmId {
    #[must_use]
    pub fn generate() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

impl Display for AlarmId {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for AlarmId {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty() {
            Err(anyhow!("Empty string"))
        } else {
            Ok(Self(value.to_owned()))
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct AlarmData {
    pub(crate) id: AlarmId,
    pub(crate) enabled: bool,
    pub(crate) name: String,
    pub(crate) time: NaiveTime,
    /// Ordered, so writing the config back yields the same bytes.
    /// A hash set's order varies per process.
    pub(crate) repeat: BTreeSet<WeekDay>,
    pub(crate) sound: Option<Sounds>,
    pub(crate) snooze_options: Option<SnoozeOptions>,
}

impl AlarmData {
    /// The sound and snooze a new alarm starts with.
    pub(crate) const DEFAULT_SOUND: Sounds = Sounds::GreenCandleMorning;
    pub(crate) const DEFAULT_SNOOZE: SnoozeOptions = SnoozeOptions {
        limit: SnoozeLimit::Three,
        duration: SnoozeDuration::FiveMinutes,
    };

    /// An enabled, unnamed alarm with the default sound and snooze.
    pub(crate) fn with_defaults(schedule: AlarmSchedule) -> Self {
        Self::new(
            true,
            String::new(),
            schedule.time,
            schedule.repeat,
            Some(Self::DEFAULT_SOUND),
            Some(Self::DEFAULT_SNOOZE),
        )
    }

    pub(crate) fn new(
        enabled: bool,
        name: String,
        time: NaiveTime,
        repeat: BTreeSet<WeekDay>,
        sound: Option<Sounds>,
        snooze_options: Option<SnoozeOptions>,
    ) -> Self {
        Self {
            id: AlarmId::generate(),
            enabled,
            name,
            time,
            repeat,
            sound,
            snooze_options,
        }
    }

    pub(crate) fn new_with_id(
        id: AlarmId,
        enabled: bool,
        name: String,
        time: NaiveTime,
        repeat: BTreeSet<WeekDay>,
        sound: Option<Sounds>,
        snooze_options: Option<SnoozeOptions>,
    ) -> Self {
        Self {
            id,
            enabled,
            name,
            time,
            repeat,
            sound,
            snooze_options,
        }
    }

    fn weekdays_to_number_string(set: &BTreeSet<WeekDay>) -> String {
        set.iter()
            .copied()
            .map(WeekDay::as_number_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn cron(&self) -> anyhow::Result<Cron> {
        cron_of(self.time, &self.repeat)
    }
}

fn cron_of(time: NaiveTime, repeat: &BTreeSet<WeekDay>) -> anyhow::Result<Cron> {
    let minute = time.minute().to_string();
    let hour = time.hour().to_string();

    let days = if repeat.is_empty() {
        "*".to_owned()
    } else {
        AlarmData::weekdays_to_number_string(repeat)
    };
    Ok(Cron::from_str(&format!("0 {minute} {hour} * * {days}"))?)
}

/// When an alarm rings: a time of day, on the weekdays it repeats on, or once when there are none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AlarmSchedule {
    pub(crate) time: NaiveTime,
    pub(crate) repeat: BTreeSet<WeekDay>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum InvalidSchedule {
    #[error("{hour}:{minute} is not a time of day")]
    Time { hour: u32, minute: u32 },
    #[error("days mask {0:#x} has bits past Sunday")]
    Days(u32),
}

const WEEK: [WeekDay; 7] = [
    WeekDay::Monday,
    WeekDay::Tuesday,
    WeekDay::Wednesday,
    WeekDay::Thursday,
    WeekDay::Friday,
    WeekDay::Saturday,
    WeekDay::Sunday,
];

fn mask_of(days: impl IntoIterator<Item = WeekDay>) -> u32 {
    days.into_iter()
        .map(|day| 1 << (day as u32 - WeekDay::Monday as u32))
        .fold(0, |mask, bit| mask | bit)
}

impl TryFrom<AlarmDraft> for AlarmSchedule {
    type Error = InvalidSchedule;

    fn try_from(
        AlarmDraft {
            hour,
            minute,
            days_mask,
        }: AlarmDraft,
    ) -> Result<Self, InvalidSchedule> {
        let time = NaiveTime::from_hms_opt(hour, minute, 0)
            .ok_or(InvalidSchedule::Time { hour, minute })?;
        if days_mask & !mask_of(WEEK) != 0 {
            return Err(InvalidSchedule::Days(days_mask));
        }
        let repeat = WEEK
            .into_iter()
            .filter(|day| days_mask & mask_of([*day]) != 0)
            .collect();
        Ok(Self { time, repeat })
    }
}

impl AlarmSchedule {
    /// When an alarm on this schedule, set at `now`, would ring:
    /// the tick its cron job would get from the scheduler.
    ///
    /// `None` when that is not ahead of `now`. In the hour a clock set back repeats,
    /// croner takes a time of day for its first pass, which may be over.
    pub(crate) fn next_ring<Z: chrono::TimeZone>(
        &self,
        now: &DateTime<Z>,
    ) -> Option<DateTime<Utc>> {
        // croner keeps the fraction of a second `now` has, which the job's own tick does not.
        let ring = cron_of(self.time, &self.repeat)
            .and_then(|cron| Ok(cron.find_next_occurrence(now, false)?))
            .inspect_err(|e| warn!(schedule = ?self, "no next ring for a schedule: {e:#}"))
            .ok()?
            .to_utc()
            .with_nanosecond(0)?;
        (ring > *now).then_some(ring)
    }

    /// The inverse of [`AlarmDraft::days_mask`].
    pub(crate) fn days_mask(&self) -> u32 {
        mask_of(self.repeat.iter().copied())
    }
}

/// An alarm with its next ring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AlarmListEntry {
    pub(crate) id: AlarmId,
    pub(crate) schedule: AlarmSchedule,
    pub(crate) enabled: bool,
    /// `None` while the alarm is off, or while bmc has no ring worked out for it.
    pub(crate) next_ring: Option<NextRing>,
}

/// When an alarm rings next, and which weekday the device's clock shows then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NextRing {
    pub(crate) at: DateTime<Utc>,
    pub(crate) local_weekday: WeekDay,
    pub(crate) kind: RingKind,
}

/// When a scheduled alarm rings next, and whether that is a pending snooze.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UpcomingRing {
    pub(crate) at: DateTime<Utc>,
    pub(crate) kind: RingKind,
}

fn alarm_list(
    alarms: Vec<AlarmData>,
    rings: &HashMap<AlarmId, UpcomingRing>,
    timezone: chrono_tz::Tz,
) -> Vec<AlarmListEntry> {
    alarms
        .into_iter()
        .map(|alarm| {
            let next_ring = rings.get(&alarm.id).map(|ring| NextRing {
                at: ring.at,
                local_weekday: ring.at.with_timezone(&timezone).weekday().into(),
                kind: ring.kind,
            });
            AlarmListEntry {
                id: alarm.id,
                schedule: AlarmSchedule {
                    time: alarm.time,
                    repeat: alarm.repeat,
                },
                enabled: alarm.enabled,
                next_ring,
            }
        })
        .collect()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct SnoozeOptions {
    pub(crate) limit: SnoozeLimit,
    pub(crate) duration: SnoozeDuration,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SnoozeLimit {
    Forever,
    Three,
    Five,
}

impl SnoozeLimit {
    pub(crate) fn limit(&self) -> Option<u32> {
        match self {
            SnoozeLimit::Forever => None,
            SnoozeLimit::Three => Some(3),
            SnoozeLimit::Five => Some(5),
        }
    }
}

#[expect(clippy::enum_variant_names)]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SnoozeDuration {
    FiveMinutes,
    TenMinutes,
    FifteenMinutes,
    ThirtyMinutes,
}

impl SnoozeDuration {
    fn duration(&self) -> Duration {
        match self {
            SnoozeDuration::FiveMinutes => Duration::from_mins(5),
            SnoozeDuration::TenMinutes => Duration::from_mins(10),
            SnoozeDuration::FifteenMinutes => Duration::from_mins(15),
            SnoozeDuration::ThirtyMinutes => Duration::from_mins(30),
        }
    }
}

#[derive(Clone, Debug)]
pub enum AlarmCmd {
    StopCurrent,
    Stop { id: AlarmId },
    Snooze,
}

#[derive(Clone, Debug)]
pub enum AlarmEvent {
    Stopped { alarm: ActiveAlarm },
    Snoozed,
    Started { alarm: ActiveAlarm },
}

#[derive(Clone, Debug)]
pub struct AlarmBus {
    tx_commands: broadcast::Sender<AlarmCmd>,
    tx_events: broadcast::Sender<AlarmEvent>,
}

impl AlarmBus {
    pub fn new() -> Self {
        let (tx_commands, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_events, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        Self {
            tx_commands,
            tx_events,
        }
    }

    pub fn stop_current(&self) {
        if let Err(err) = self.tx_commands.send(AlarmCmd::StopCurrent) {
            warn!(error = %err, "Failed to send StopCurrent command, no active receivers");
        }
    }

    /// Dismiss `id` if it is the alarm currently ringing.
    pub fn stop_alarm(&self, id: &AlarmId) {
        if let Err(err) = self.tx_commands.send(AlarmCmd::Stop { id: id.clone() }) {
            warn!(alarm_id = %id, error = %err, "Failed to send Stop command, no active receivers");
        }
    }

    pub fn snooze(&self) {
        if let Err(err) = self.tx_commands.send(AlarmCmd::Snooze) {
            warn!(error = %err, "Failed to send Snooze command, no active receivers");
        }
    }

    pub fn send_event(&self, event: AlarmEvent) {
        if let Err(err) = self.tx_events.send(event) {
            warn!(error = %err, "Failed to send alarm event, no active receivers");
        }
    }

    pub fn subscribe_commands(&self) -> broadcast::Receiver<AlarmCmd> {
        self.tx_commands.subscribe()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<AlarmEvent> {
        self.tx_events.subscribe()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveAlarm {
    pub(crate) data: AlarmData,
    pub(crate) snooze_count: u32,
}

impl Deref for ActiveAlarm {
    type Target = AlarmData;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl DerefMut for ActiveAlarm {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl AsRef<AlarmData> for ActiveAlarm {
    fn as_ref(&self) -> &AlarmData {
        self
    }
}

impl AsMut<AlarmData> for ActiveAlarm {
    fn as_mut(&mut self) -> &mut AlarmData {
        self
    }
}

impl From<AlarmData> for ActiveAlarm {
    fn from(value: AlarmData) -> Self {
        Self {
            data: value,
            snooze_count: 0,
        }
    }
}

impl ActiveAlarm {
    /// Whether this firing may still be snoozed: snooze is configured,
    /// and the per-firing count is below the limit (`Forever` has none).
    pub(crate) fn snooze_allowed(&self) -> bool {
        self.snooze_options
            .as_ref()
            .is_some_and(|opts| opts.limit.limit().is_none_or(|max| self.snooze_count < max))
    }
}

#[derive(Debug)]
pub(crate) struct CurrentRunningAlarm {
    pub(crate) alarm: ActiveAlarm,
    pub(crate) cancellation_token: CancellationToken,
    pub(crate) sound_join_handle: Option<JoinHandle<()>>,
    pub(crate) timeout_join_handle: JoinHandle<()>,
}

impl CurrentRunningAlarm {
    fn new(
        alarm: ActiveAlarm,
        cancellation_token: CancellationToken,
        sound_join_handle: Option<JoinHandle<()>>,
        timeout_join_handle: JoinHandle<()>,
    ) -> Self {
        Self {
            alarm,
            cancellation_token,
            sound_join_handle,
            timeout_join_handle,
        }
    }

    async fn cancel(self) {
        self.cancellation_token.cancel();
        if let Some(handle) = self.sound_join_handle
            && let Err(err) = handle.await
        {
            warn!(alarm_id = %self.alarm.id, error = %err, "Sound task panicked during cancellation");
        }
        if let Err(err) = self.timeout_join_handle.await {
            warn!(alarm_id = %self.alarm.id, error = %err, "Timeout task panicked during cancellation");
        }
    }
}

/// Per-scheduled-alarm bookkeeping: cron job id, display name and the schedule its job runs on.
#[derive(Clone, Debug)]
struct ScheduledAlarm {
    job_id: Uuid,
    name: String,
    schedule: AlarmSchedule,
}

/// Outstanding snooze waiting to re-fire. `cancel`
/// halts the spawned sleep task on stop / removal
/// so the alarm doesn't re-fire after the user stops it.
#[derive(Debug)]
struct PendingSnooze {
    cancel: CancellationToken,
    fire_at_utc_ms: i64,
    name: String,
}

#[derive(Clone, Debug)]
struct AlarmScheduler {
    scheduler: JobScheduler,
    active_alarms: Arc<Mutex<HashMap<AlarmId, ScheduledAlarm>>>,
    alarm_bus: AlarmBus,
    timezone_receiver: tokio::sync::watch::Receiver<Timezone>,
    alarm_sender: mpsc::Sender<ActiveAlarm>,
    current_alarm: Arc<Mutex<Option<CurrentRunningAlarm>>>,
    sound_controller: SoundController,
    next_alarm_sender: tokio::sync::watch::Sender<Option<NextAlarm>>,
    /// When each scheduled alarm rings next, a pending snooze included.
    next_rings_sender: tokio::sync::watch::Sender<HashMap<AlarmId, UpcomingRing>>,
    /// Snoozes that haven't fired yet, keyed by alarm id.
    pending_snoozes: Arc<Mutex<HashMap<AlarmId, PendingSnooze>>>,
}

impl AlarmScheduler {
    const SCHEDULER_SOURCE: &str = "Alarm";
    const ALARM_TIMEOUT: Duration = Duration::from_mins(10);

    fn init(
        scheduler: JobScheduler,
        alarm_bus: AlarmBus,
        timezone_receiver: tokio::sync::watch::Receiver<Timezone>,
        clock_steps: tokio::sync::watch::Receiver<u64>,
        sound_controller: SoundController,
    ) -> Self {
        let (alarm_sender, alarm_receiver) = mpsc::channel(1);
        let (next_alarm_sender, _) = tokio::sync::watch::channel(None);
        let (next_rings_sender, _) = tokio::sync::watch::channel(HashMap::new());

        let this = Self {
            scheduler,
            active_alarms: Arc::default(),
            alarm_bus,
            timezone_receiver,
            alarm_sender,
            current_alarm: Arc::default(),
            sound_controller,
            next_alarm_sender,
            next_rings_sender,
            pending_snoozes: Arc::default(),
        };

        this.spawn_ring_clock_listener(clock_steps);
        this.spawn_alarm_handle(alarm_receiver);
        this.spawn_command_handle();

        this
    }

    /// Works the rings out again when the zone changes or the wall clock steps,
    /// either of which moves where now falls against every schedule.
    fn spawn_ring_clock_listener(&self, mut clock_steps: tokio::sync::watch::Receiver<u64>) {
        tokio::spawn({
            let mut self_ = self.clone();
            async move {
                // Off Linux nothing counts steps, and the receiver comes closed.
                let mut steps_counted = true;
                loop {
                    tokio::select! {
                        zone = self_.timezone_receiver.changed() => {
                            if zone.is_err() {
                                break;
                            }
                        }
                        step = clock_steps.changed(), if steps_counted => {
                            if step.is_err() {
                                steps_counted = false;
                                continue;
                            }
                        }
                    }
                    self_.recompute_next_alarm_time().await;
                }
            }
        });
    }

    fn spawn_alarm_handle(&self, mut alarm_receiver: mpsc::Receiver<ActiveAlarm>) {
        tokio::spawn({
            let self_ = self.clone();
            async move {
                while let Some(active_alarm) = alarm_receiver.recv().await {
                    let alarm_id = &active_alarm.id;
                    let alarm_name = &active_alarm.name;
                    let alarm_time = active_alarm.time;
                    let snooze_count = active_alarm.snooze_count;
                    info!(
                        alarm_id = %alarm_id,
                        alarm_name = %alarm_name,
                        alarm_time = %alarm_time,
                        snooze_count = snooze_count,
                        "Starting alarm"
                    );

                    // A firing already queued here outruns a removal or disable:
                    // a snooze re-fire clears its pending entry before sending,
                    // so cancelling the snooze no longer stops it.
                    if !self_
                        .active_alarms
                        .lock()
                        .await
                        .contains_key(&active_alarm.id)
                    {
                        continue;
                    }

                    self_.cancel_current_alarm().await;

                    let token = CancellationToken::new();

                    // NOTE: Spawn task with playing alarm sound.
                    // Reason why this task isn't in the tokio::select! section below is
                    // that bmc-audio crate uses tokio::select! internally for playing sound
                    // and cancelling of the process. Having this part in tokio::select!
                    // could lead to errors when cancelling sound playing.
                    let sound_join_handle = if let Some(sound) = active_alarm.data.sound.clone() {
                        Some(tokio::spawn({
                            let sound_controller = self_.sound_controller.clone();
                            let token = token.clone();

                            async move { sound_controller.play_until_cancelled(sound, token).await }
                        }))
                    } else {
                        None
                    };

                    // NOTE: Spawn timeout for the alarm
                    let timeout_join_handle = tokio::spawn({
                        let alarm_id = active_alarm.id.clone();
                        let alarm_bus = self_.alarm_bus.clone();
                        let token = token.clone();
                        let current_alarm = self_.current_alarm.clone();

                        async move {
                            let deadline =
                                tokio::time::sleep_until(Instant::now() + Self::ALARM_TIMEOUT);
                            tokio::pin!(deadline);

                            tokio::select! {
                                () = token.cancelled() => {
                                    info!(alarm_id = %alarm_id, "Alarm cancelled before timeout");
                                }
                                () = &mut deadline => {
                                    info!(alarm_id = %alarm_id, timeout_minutes = 10, "Alarm timed out, auto-stopping");
                                    token.cancel();
                                    // A dismiss landing this same instant may already hold the alarm;
                                    // then it owns the `Stopped`, and this branch has nothing to announce.
                                    let mut slot = current_alarm.lock().await;
                                    if let Some(stopped) = slot.take_if(|c| c.alarm.id == alarm_id) {
                                        alarm_bus.send_event(AlarmEvent::Stopped { alarm: stopped.alarm.clone() });
                                    }
                                }
                            }
                        }
                    });

                    // Store the slot before announcing the alarm, and emit
                    // while still holding the lock: a dismiss/snooze racing in
                    // after `Started` must find the slot populated (or it
                    // silently no-ops), and must not be able to take it before
                    // the emit (listeners would see Stopped before Started).
                    {
                        let mut current_alarm_guard = self_.current_alarm.lock().await;
                        *current_alarm_guard = Some(CurrentRunningAlarm::new(
                            active_alarm.clone(),
                            token,
                            sound_join_handle,
                            timeout_join_handle,
                        ));
                        self_.alarm_bus.send_event(AlarmEvent::Started {
                            alarm: active_alarm,
                        });
                    }

                    self_.recompute_next_alarm_time().await;
                }
            }
        });
    }

    fn spawn_command_handle(&self) {
        tokio::spawn({
            let self_ = self.clone();
            let mut rx = self_.alarm_bus.subscribe_commands();

            async move {
                loop {
                    let cmd = match rx.recv().await {
                        Ok(cmd) => cmd,
                        // Lagging only drops stale commands; the handler must
                        // survive, or nothing can ever stop/snooze an alarm
                        // again (a burst of taps overflows the 8-slot buffer).
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            warn!(skipped = n, "alarm command receiver lagged");
                            continue;
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    };
                    match cmd {
                        AlarmCmd::StopCurrent => {
                            info!("Received StopCurrent command");
                            self_.cancel_current_alarm().await;
                        }
                        AlarmCmd::Stop { id } => {
                            info!(alarm_id = %id, "Received Stop command");
                            // `remove()` drops the pending snooze as well, but it may run too early:
                            // a Snooze queued before this command registers its entry only after the join.
                            // This arm runs after that Snooze, so it is the drop that sees the entry.
                            let pending = self_.pending_snoozes.lock().await.remove(&id);
                            if let Some(pending) = pending {
                                pending.cancel.cancel();
                                self_.recompute_next_alarm_time().await;
                            }
                            self_
                                .stop_current_if(|current| current.alarm.id == id)
                                .await;
                        }
                        AlarmCmd::Snooze => self_.handle_snooze_command().await,
                    }
                }
            }
        });
    }

    /// If snooze limit is not reached yet, stop the running alarm
    /// and register a cancellable pending snooze that re-fires through
    /// `alarm_sender`. Re-snoozing the same alarm cancels the prior pending entry.
    async fn handle_snooze_command(&self) {
        info!("Received Snooze command");
        let active_alarm = {
            let mut current_alarm = self.current_alarm.lock().await;
            let Some(active_alarm) = current_alarm.as_ref() else {
                return;
            };

            // Snooze must be both enabled and under its limit. Checking here --
            // before anything is taken, cancelled, or a `Snoozed` event is sent
            // -- leaves the alarm ringing (only "Stop" applies) when snooze is
            // not on offer, so a stale or spurious snooze request cannot silence
            // a no-snooze alarm with nothing left to re-fire.
            if !active_alarm.alarm.snooze_allowed() {
                return;
            }

            let active_alarm = current_alarm
                .take()
                .expect("BUG: alarm present, checked above");
            // Under the guard for the same reason `stop_current_if` sends `Stopped` there.
            self.alarm_bus.send_event(AlarmEvent::Snoozed);
            active_alarm
        };

        let mut alarm = active_alarm.alarm.clone();
        active_alarm.cancel().await;

        let snooze = alarm
            .snooze_options
            .as_ref()
            .expect("BUG: snooze_allowed guarantees snooze_options is Some");
        let duration = snooze.duration.duration();
        let fire_at_utc_ms = chrono::Utc::now().timestamp_millis().saturating_add(
            i64::try_from(duration.as_millis()).expect("BUG: snooze duration must fit in i64 ms"),
        );
        let cancel = CancellationToken::new();
        let alarm_id = alarm.id.clone();
        alarm.snooze_count += 1;
        let snooze_count = alarm.snooze_count;

        let stale = self.pending_snoozes.lock().await.insert(
            alarm_id.clone(),
            PendingSnooze {
                cancel: cancel.clone(),
                fire_at_utc_ms,
                name: alarm.name.clone(),
            },
        );
        if let Some(stale) = stale {
            stale.cancel.cancel();
        }
        self.recompute_next_alarm_time().await;

        let self_ = self.clone();
        let alarm_id_log = alarm_id.clone();
        tokio::spawn(async move {
            info!(
                alarm_id = %alarm_id_log,
                snooze_count = snooze_count,
                snooze_duration_secs = duration.as_secs(),
                "Alarm snoozed, will retrigger after duration"
            );
            tokio::select! {
                () = tokio::time::sleep(duration) => {
                    self_.pending_snoozes.lock().await.remove(&alarm_id);
                    self_.recompute_next_alarm_time().await;
                    if let Err(err) = self_.alarm_sender.send(alarm).await {
                        warn!(error = %err, "Failed to trigger snoozed alarm");
                    }
                }
                () = cancel.cancelled() => {
                    info!(
                        alarm_id = %alarm_id_log,
                        "Snoozed alarm cancelled before retrigger"
                    );
                }
            }
        });
    }

    async fn cancel_current_alarm(&self) {
        if let Some(alarm) = self.stop_current_if(|_| true).await {
            info!(alarm_id = %alarm.id, alarm_name = %alarm.name, "Cancelled active alarm");
        }
    }

    /// Stop the ringing alarm if `matches` accepts it.
    ///
    /// `Stopped` is sent under the guard that empties the slot,
    /// `Started` under the one that fills it, so the lock orders them:
    /// a firing that lands mid-stop never announces itself first.
    /// Listeners match `Stopped` without the id,
    /// so the reverse order would dismiss the new alarm while it rings.
    /// The joins run with the guard gone: the timeout task's deadline branch takes this lock.
    async fn stop_current_if(
        &self,
        matches: impl FnOnce(&CurrentRunningAlarm) -> bool,
    ) -> Option<ActiveAlarm> {
        let stopped = {
            let mut slot = self.current_alarm.lock().await;
            let stopped = slot.take_if(|current| matches(current));
            if let Some(stopped) = &stopped {
                self.alarm_bus.send_event(AlarmEvent::Stopped {
                    alarm: stopped.alarm.clone(),
                });
            }
            stopped
        }?;

        let alarm = stopped.alarm.clone();
        stopped.cancel().await;
        Some(alarm)
    }

    async fn schedule(&self, alarm_data: AlarmData) -> anyhow::Result<()> {
        let cron = alarm_data.cron()?;
        let sender = self.alarm_sender.clone();

        let task = {
            let sender = sender.clone();
            let alarm_data = alarm_data.clone();
            move || {
                let sender = sender.clone();
                let alarm_data = alarm_data.clone();
                Box::pin(async move {
                    if let Err(err) = sender.send(alarm_data.into()).await {
                        warn!(error = %err, "Failed to trigger scheduled alarm");
                    }
                }) as Pin<Box<dyn Future<Output = ()> + Send>>
            }
        };

        let schedule_id = self
            .scheduler
            .schedule(
                Schedule::Cron(cron),
                Task::Async(Box::new(task)),
                JobConfig::new(Self::SCHEDULER_SOURCE),
            )
            .await?;

        self.active_alarms.lock().await.insert(
            alarm_data.id.clone(),
            ScheduledAlarm {
                job_id: schedule_id,
                name: alarm_data.name.clone(),
                schedule: AlarmSchedule {
                    time: alarm_data.time,
                    repeat: alarm_data.repeat.clone(),
                },
            },
        );

        info!(
            alarm_id = %alarm_data.id,
            alarm_name = %alarm_data.name,
            alarm_time = %alarm_data.time,
            "Alarm scheduled successfully"
        );

        self.recompute_next_alarm_time().await;

        Ok(())
    }

    async fn remove(&self, id: &AlarmId) -> anyhow::Result<()> {
        // Guard dropped first: the cancel below touches the crontab,
        // and every firing takes this lock.
        let scheduled = self.active_alarms.lock().await.remove(id);
        let cancel_result = if let Some(scheduled) = scheduled {
            self.alarm_bus.stop_alarm(id);

            self.scheduler
                .cancel(&scheduled.job_id)
                .await
                .map_err(|e| anyhow!("Failed to remove scheduled alarm, err: {e}"))
        } else {
            Ok(())
        };

        // A surviving snooze would show the removed alarm on the widget as next;
        // its re-fire is caught by the `active_alarms` check on every firing.
        // Runs even on a failed cancel: the alarm has already left `active_alarms`.
        if let Some(pending) = self.pending_snoozes.lock().await.remove(id) {
            pending.cancel.cancel();
        }

        self.recompute_next_alarm_time().await;
        cancel_result
    }

    async fn recompute_next_alarm_time(&self) {
        let rings = recompute_and_broadcast_next_alarm(
            self.scheduler.timezone(),
            Utc::now(),
            &self.active_alarms,
            &self.pending_snoozes,
            &self.next_alarm_sender,
        )
        .await;
        self.next_rings_sender.send_if_modified(|current| {
            if *current == rings {
                false
            } else {
                *current = rings;
                true
            }
        });
    }
}

/// When each scheduled alarm rings next after `now`: its schedule's next ring in `timezone`,
/// or its pending snooze when that comes first.
///
/// Worked out from the schedules rather than read from the scheduler's jobs:
/// on a zone change the scheduler re-adds its jobs from a listener of its own,
/// in no fixed order with ours, so their ticks may still be the old zone's.
async fn next_rings(
    timezone: chrono_tz::Tz,
    now: DateTime<Utc>,
    active_alarms: &Mutex<HashMap<AlarmId, ScheduledAlarm>>,
    pending_snoozes: &Mutex<HashMap<AlarmId, PendingSnooze>>,
) -> HashMap<AlarmId, UpcomingRing> {
    let local_now = now.with_timezone(&timezone);
    let mut rings: HashMap<AlarmId, UpcomingRing> = active_alarms
        .lock()
        .await
        .iter()
        .filter_map(|(alarm_id, scheduled)| {
            let at = scheduled.schedule.next_ring(&local_now)?;
            Some((
                alarm_id.clone(),
                UpcomingRing {
                    at,
                    kind: RingKind::Scheduled,
                },
            ))
        })
        .collect();
    for (alarm_id, snooze) in pending_snoozes.lock().await.iter() {
        let Some(fire_at) = DateTime::from_timestamp_millis(snooze.fire_at_utc_ms) else {
            continue;
        };
        let snoozed = UpcomingRing {
            at: fire_at,
            kind: RingKind::Snoozed,
        };
        rings
            .entry(alarm_id.clone())
            .and_modify(|ring| {
                if fire_at < ring.at {
                    *ring = snoozed;
                }
            })
            .or_insert(snoozed);
    }
    rings
}

/// Work out when each alarm rings next, and broadcast the soonest on `next_alarm_sender`,
/// so the widgets' next alarm and the tray's list come from one look at the schedules.
///
/// Extracted from `AlarmScheduler::recompute_next_alarm_time`
/// so the behavior is unit-testable without standing up
/// the full controller.
async fn recompute_and_broadcast_next_alarm(
    timezone: chrono_tz::Tz,
    now: DateTime<Utc>,
    active_alarms: &Mutex<HashMap<AlarmId, ScheduledAlarm>>,
    pending_snoozes: &Mutex<HashMap<AlarmId, PendingSnooze>>,
    next_alarm_sender: &tokio::sync::watch::Sender<Option<NextAlarm>>,
) -> HashMap<AlarmId, UpcomingRing> {
    let rings = next_rings(timezone, now, active_alarms, pending_snoozes).await;
    let next_alarm = soonest_ring(&rings, active_alarms, pending_snoozes).await;

    info!(next_alarm = ?next_alarm, "Recomputed next alarm time");
    // Fired on every scheduler tick, even on no changes to the next alarm.
    next_alarm_sender.send_if_modified(|current| {
        if *current == next_alarm {
            false
        } else {
            *current = next_alarm;
            true
        }
    });
    rings
}

/// The soonest of `rings`, named as its alarm or its snooze is.
/// A ring whose snooze fired or whose alarm went since `rings` was taken has no name to give,
/// and the next one stands in for it.
async fn soonest_ring(
    rings: &HashMap<AlarmId, UpcomingRing>,
    active_alarms: &Mutex<HashMap<AlarmId, ScheduledAlarm>>,
    pending_snoozes: &Mutex<HashMap<AlarmId, PendingSnooze>>,
) -> Option<NextAlarm> {
    let mut by_time: Vec<_> = rings.iter().collect();
    by_time.sort_by_key(|(alarm_id, ring)| (ring.at, *alarm_id));
    for (alarm_id, ring) in by_time {
        let name = if ring.kind == RingKind::Snoozed {
            pending_snoozes
                .lock()
                .await
                .get(alarm_id)
                .map(|snooze| snooze.name.clone())
        } else {
            active_alarms
                .lock()
                .await
                .get(alarm_id)
                .map(|scheduled| scheduled.name.clone())
        };
        if let Some(name) = name {
            return Some(NextAlarm {
                fire_at_utc_ms: ring.at.timestamp_millis(),
                name,
            });
        }
    }
    None
}

#[derive(Debug)]
pub(crate) enum AlarmBackend {
    Supported(AlarmController),
    Unsupported {
        // Held only to keep the channel open; closing it signals shutdown.
        next_alarm_sender: tokio::sync::watch::Sender<Option<NextAlarm>>,
    },
}

impl AlarmBackend {
    pub(crate) async fn init(
        alarm_supported: bool,
        config_handle: Arc<RwLock<ConfigHandle>>,
        scheduler: JobScheduler,
        sound_controller: SoundController,
        alarm_bus: AlarmBus,
        timezone_receiver: tokio::sync::watch::Receiver<Timezone>,
        clock_steps: tokio::sync::watch::Receiver<u64>,
    ) -> Self {
        if alarm_supported {
            Self::Supported(
                AlarmController::init(
                    config_handle,
                    scheduler,
                    sound_controller,
                    alarm_bus,
                    timezone_receiver,
                    clock_steps,
                )
                .await,
            )
        } else {
            let (next_alarm_sender, _) = tokio::sync::watch::channel(None);
            Self::Unsupported { next_alarm_sender }
        }
    }

    pub(crate) fn controller(&self) -> Option<AlarmController> {
        match self {
            Self::Supported(controller) => Some(controller.clone()),
            Self::Unsupported { .. } => None,
        }
    }

    pub(crate) fn subscribe_next_alarm(&self) -> tokio::sync::watch::Receiver<Option<NextAlarm>> {
        match self {
            Self::Supported(controller) => controller.subscribe_next_alarm(),
            Self::Unsupported { next_alarm_sender } => next_alarm_sender.subscribe(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AlarmController {
    config_handle: Arc<RwLock<ConfigHandle>>,
    scheduler: AlarmScheduler,
    list_sender: tokio::sync::watch::Sender<Vec<AlarmListEntry>>,
}

impl AlarmController {
    pub(crate) async fn init(
        config_handle: Arc<RwLock<ConfigHandle>>,
        scheduler: JobScheduler,
        sound_controller: SoundController,
        alarm_bus: AlarmBus,
        timezone_receiver: tokio::sync::watch::Receiver<Timezone>,
        clock_steps: tokio::sync::watch::Receiver<u64>,
    ) -> Self {
        let scheduler = AlarmScheduler::init(
            scheduler,
            alarm_bus.clone(),
            timezone_receiver,
            clock_steps,
            sound_controller,
        );

        for alarm_data in config_handle
            .clone()
            .read()
            .await
            .alarms()
            .into_iter()
            .filter(|alarm| alarm.enabled)
        {
            let alarm_id = alarm_data.id.clone();
            if let Err(err) = scheduler.schedule(alarm_data).await {
                error!(%alarm_id, ?err, "Failed to schedule alarm job");
            }
        }

        let (list_sender, _) = tokio::sync::watch::channel(Vec::new());
        let controller = Self {
            config_handle,
            scheduler,
            list_sender,
        };
        let mut rings = controller.scheduler.next_rings_sender.subscribe();
        controller.publish_list(controller.alarms().await);

        tokio::spawn({
            let self_ = controller.clone();
            async move {
                while rings.changed().await.is_ok() {
                    // Published under the lock, as every change does,
                    // so a change committed after this read cannot be overwritten by it.
                    let config = self_.config_handle.read().await;
                    self_.publish_list(config.alarms());
                }
            }
        });

        let self_ = controller.clone();

        tokio::spawn(async move {
            let mut rx = alarm_bus.subscribe_events();

            loop {
                let event = match rx.recv().await {
                    Ok(event) => event,
                    // Skipping stale events must not kill the subscriber; only
                    // a closed bus ends it.
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!(skipped = n, "alarm event receiver lagged");
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if let AlarmEvent::Stopped { alarm } = event
                    && let Err(err) = self_.disable_rung_one_shot(&alarm).await
                {
                    warn!(alarm_id = %alarm.id, error = ?err, "Failed to disable non-repeating alarm after it was triggered");
                }
            }
        });

        controller
    }

    /// Subscribe to the soonest-to-fire alarm watch channel.
    pub(crate) fn subscribe_next_alarm(&self) -> tokio::sync::watch::Receiver<Option<NextAlarm>> {
        self.scheduler.next_alarm_sender.subscribe()
    }

    /// Every alarm with its next ring, republished on each change to either.
    pub(crate) fn subscribe_alarm_list(&self) -> tokio::sync::watch::Receiver<Vec<AlarmListEntry>> {
        self.list_sender.subscribe()
    }

    fn publish_list(&self, alarms: Vec<AlarmData>) {
        let entries = alarm_list(
            alarms,
            &self.scheduler.next_rings_sender.borrow(),
            self.scheduler.scheduler.timezone(),
        );
        self.list_sender.send_if_modified(|current| {
            let changed = *current != entries;
            *current = entries;
            changed
        });
    }

    /// When an alarm on `schedule` would ring if it were set now.
    pub(crate) fn next_ring_of(&self, schedule: &AlarmSchedule) -> Option<DateTime<Utc>> {
        let timezone = self.scheduler.scheduler.timezone();
        schedule.next_ring(&Utc::now().with_timezone(&timezone))
    }

    pub(crate) async fn alarms(&self) -> Vec<AlarmData> {
        self.config_handle.read().await.alarms()
    }

    pub(crate) async fn add_alarm(&self, alarm_data: AlarmData) -> Result<(), AlarmError> {
        let mut config = self.config_handle.write().await;
        let mut temp_config = config.clone();

        let alarm_id = alarm_data.id.clone();

        if alarm_data.enabled {
            self.scheduler
                .schedule(alarm_data.clone())
                .await
                .map_err(|err| {
                    error!(alarm_id = %alarm_id, error = ?err, "Failed to schedule alarm");
                    AlarmError::ScheduleAlarm
                })?;
        }

        temp_config.add_alarm(alarm_data);

        if let Err(err) = temp_config.save().await {
            error!(alarm_id = %alarm_id, error = ?err, "Failed to save alarm configuration");

            _ = self
                .scheduler
                .remove(&alarm_id)
                .await
                .inspect_err(|err| error!(alarm_id = %alarm_id, error = ?err, "Failed to remove alarm from scheduler during rollback"));

            return Err(AlarmError::SyncToStorage);
        }
        *config = temp_config;
        self.publish_list(config.alarms());

        info!(alarm_id = %alarm_id, "Alarm created successfully");

        Ok(())
    }

    pub(crate) async fn add_new(&self, schedule: AlarmSchedule) -> Result<AlarmId, AlarmError> {
        let alarm = AlarmData::with_defaults(schedule);
        let alarm_id = alarm.id.clone();
        self.add_alarm(alarm).await?;
        Ok(alarm_id)
    }

    pub(crate) async fn set_alarm(&self, alarm_data: AlarmData) -> Result<(), AlarmError> {
        let alarm_id = alarm_data.id.clone();
        self.modify(&alarm_id, |stored| *stored = alarm_data)
            .await?;
        info!(alarm_id = %alarm_id, "Alarm updated successfully");
        Ok(())
    }

    /// Move an alarm to a new time and days and turn it on, as a time set for an alarm
    /// is one it is meant to ring at; its name, sound and snooze stay.
    pub(crate) async fn reschedule(
        &self,
        alarm_id: &AlarmId,
        schedule: AlarmSchedule,
    ) -> Result<(), AlarmError> {
        self.modify(alarm_id, |stored| {
            stored.time = schedule.time;
            stored.repeat = schedule.repeat;
            stored.enabled = true;
        })
        .await?;
        info!(alarm_id = %alarm_id, "Alarm rescheduled successfully");
        Ok(())
    }

    /// Change a stored alarm and schedule it anew.
    ///
    /// `change` gets the alarm as stored, under the config lock, so a change of a few fields
    /// (`reschedule`, `set_enabled`) keeps what another client changed meanwhile;
    /// `set_alarm` replaces the whole record, as the web app's form sends it.
    /// A change that leaves the alarm as it was, and scheduled as it should be,
    /// touches nothing, so a pending snooze survives it.
    /// One the scheduler lost to a failed write is scheduled again.
    async fn modify(
        &self,
        alarm_id: &AlarmId,
        change: impl FnOnce(&mut AlarmData),
    ) -> Result<(), AlarmError> {
        let mut config = self.config_handle.write().await;
        let mut temp_config = config.clone();

        let stored = config
            .alarms()
            .into_iter()
            .find(|alarm| alarm.id == *alarm_id)
            .ok_or_else(|| {
                warn!(alarm_id = %alarm_id, "Failed to update alarm: Alarm not found");
                AlarmError::NotFound
            })?;
        let mut alarm_data = stored.clone();
        change(&mut alarm_data);
        let scheduled = self
            .scheduler
            .active_alarms
            .lock()
            .await
            .contains_key(alarm_id);
        if alarm_data == stored && scheduled == stored.enabled {
            return Ok(());
        }

        self.scheduler.remove(alarm_id).await.map_err(|err| {
            warn!(alarm_id = %alarm_id, error = ?err, "Failed to remove alarm from scheduler");
            AlarmError::RemoveAlarm
        })?;

        if alarm_data.enabled {
            self.scheduler
                .schedule(alarm_data.clone())
                .await
                .map_err(|err| {
                    warn!(alarm_id = %alarm_id, error = ?err, "Failed to schedule updated alarm");
                    AlarmError::ScheduleAlarm
                })?;
        }

        temp_config.set_alarm(alarm_data);

        if let Err(err) = temp_config.save().await {
            warn!(alarm_id = %alarm_id, error = ?err, "Failed to save updated alarm configuration");

            _ = self
                .scheduler
                .remove(alarm_id)
                .await
                .inspect_err(|err| warn!(alarm_id = %alarm_id, error = ?err, "Failed to remove alarm from scheduler during rollback"));

            return Err(AlarmError::SyncToStorage);
        }

        *config = temp_config;
        self.publish_list(config.alarms());
        Ok(())
    }

    pub(crate) async fn remove_alarm(&self, alarm_id: AlarmId) -> Result<(), AlarmError> {
        let mut config = self.config_handle.write().await;
        let mut temp_config = config.clone();

        if !config.alarms().iter().any(|alarm| alarm.id == alarm_id) {
            warn!(alarm_id = %alarm_id, "Failed to remove alarm: Alarm not found");
            return Err(AlarmError::NotFound);
        }

        self.scheduler.remove(&alarm_id).await.map_err(|err| {
            warn!(alarm_id = %alarm_id, error = ?err, "Failed to remove alarm from scheduler");
            AlarmError::RemoveAlarm
        })?;

        temp_config.remove_alarm(&alarm_id);

        temp_config.save().await.map_err(|err| {
            warn!(alarm_id = %alarm_id, error = ?err, "Failed to save configuration after removing alarm");
            AlarmError::SyncToStorage
        })?;

        *config = temp_config;
        self.publish_list(config.alarms());

        info!(alarm_id = %alarm_id, "Alarm removed successfully");

        Ok(())
    }

    /// Turns a one-time alarm off once it has rung, unless its time or days changed while it rang:
    /// saving a ringing alarm stops the ring, and the new time is one the user means it to ring at.
    async fn disable_rung_one_shot(&self, rung: &AlarmData) -> Result<(), AlarmError> {
        if !self.alarms().await.iter().any(|alarm| alarm.id == rung.id) {
            return Ok(());
        }
        let mut disabled = false;
        self.modify(&rung.id, |stored| {
            if stored.enabled
                && stored.repeat.is_empty()
                && rung.repeat.is_empty()
                && stored.time == rung.time
            {
                stored.enabled = false;
                disabled = true;
            }
        })
        .await?;
        if disabled {
            info!(alarm_id = %rung.id, "One-time alarm disabled after it rang");
        }
        Ok(())
    }

    pub(crate) async fn set_enabled(
        &self,
        alarm_id: AlarmId,
        enabled: bool,
    ) -> Result<(), AlarmError> {
        self.modify(&alarm_id, |stored| stored.enabled = enabled)
            .await?;

        if enabled {
            info!(alarm_id = %alarm_id, "Alarm enabled successfully");
        } else {
            info!(alarm_id = %alarm_id, "Alarm disabled successfully");
        }

        Ok(())
    }
}

#[derive(Error, Debug)]
pub(crate) enum AlarmError {
    #[error("Failed to save configuration.")]
    SyncToStorage,
    #[error("Alarm not found")]
    NotFound,
    #[error("Failed to schedule alarm")]
    ScheduleAlarm,
    #[error("Failed to remove alarm")]
    RemoveAlarm,
}

#[cfg(test)]
pub(crate) mod tests;
