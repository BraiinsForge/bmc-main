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

//! The alarm editor's state: the draft, the arrow held or the wheel rolling,
//! and what it is doing besides editing: a request out to bmc, or a question open.
//!
//! It answers touches with what the tray should do and leaves the requests to the caller:
//! the caller sends them, matches their results, and hands each result back.

use std::time::{Duration, Instant, SystemTime};

use bmc_forge_ui::time_wheel::{
    Arrow, ArrowIcons, Clock, Period, ROW_PITCH, Roll, Step, StepField, Tap, TimeWheel,
    WHEEL_HEIGHT, WheelPart, split_roll,
};
use bmc_render::animation::apply_easing;
use bmc_render::ui::Easing;
use bmc_system_overlay::{AlarmNextRing, Days, ListedAlarm, TouchInput};

use crate::PENDING_SHOWS_AFTER;
use crate::ui::settings::RequestView;
use crate::ui::settings::alarms::Failure;
use crate::ui::settings::alarms::editor::{
    CLOSE_KEY, CONFIRM_CANCEL_KEY, CONFIRM_DELETE_KEY, CONFIRM_OUTSIDE_KEY, DELETE_KEY,
    DISCARD_KEEP_KEY, DISCARD_KEY, DISCARD_OUTSIDE_KEY, EditorKind, EditorView, OVERWRITE_KEEP_KEY,
    OVERWRITE_KEY, OVERWRITE_OUTSIDE_KEY, QuestionView, SAVE_KEY, WHEEL_KEY, day_key, wheel_key,
};
use crate::ui::settings::clock::Weekday;

const NEW_ALARM_HOUR: u32 = 7;
/// A held arrow starts repeating after this.
const HOLD_DELAY: Duration = Duration::from_millis(400);
/// Then it steps once per this.
const REPEAT_EVERY: Duration = Duration::from_millis(125);
/// After this many repeats a held minute arrow jumps to the next five.
const FIVES_AFTER: u32 = 5;
/// A finger moving this far on a wheel rolls it rather than resting there.
const SWIPE_STARTS_AT: f32 = 10.0;
/// How long a wheel's speed carries it on after the finger lifts, in seconds.
const COAST: f32 = 0.325;
/// Two frames closer together than this give no speed worth trusting: the finger barely moved.
const SPEED_SAMPLE_MIN: Duration = Duration::from_millis(8);
/// A speed older than this at the lift is a finger that came to rest: a resting finger sends no
/// frames, so its last speed is from before it stopped. Three frames at the tray's cadence.
const SPEED_STALE_AFTER: Duration = Duration::from_millis(100);
/// The most rows a flick coasts, so one wild speed reading cannot spin a wheel round.
const MAX_COAST_ROWS: f32 = 12.0;
/// A wheel settles onto its row over this, plus a little for each row it coasts.
const SETTLE_MS: f32 = 260.0;
const SETTLE_MS_PER_ROW: f32 = 40.0;
const SETTLE_MS_MAX: f32 = 900.0;
const ARROWS: [Arrow; 4] = [
    Arrow {
        field: StepField::Hour,
        step: Step::Up,
    },
    Arrow {
        field: StepField::Hour,
        step: Step::Down,
    },
    Arrow {
        field: StepField::Minute,
        step: Step::Up,
    },
    Arrow {
        field: StepField::Minute,
        step: Step::Down,
    },
];
const FIELDS: [StepField; 2] = [StepField::Hour, StepField::Minute];

/// The time and days being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draft {
    pub hour: u32,
    pub minute: u32,
    pub days: Days,
}

impl Draft {
    /// Whether no day of the week is lit, so the alarm rings once.
    #[must_use]
    pub fn rings_once(self) -> bool {
        self.days.is_empty()
    }

    fn toggle(&mut self, day: Weekday) {
        self.days.toggle(day.day());
    }

    /// The draft at the time the wheel selects, `roll` rolled in and `tap` applied,
    /// so it moves as the wheel shows it: minutes carry into the hour.
    fn selected(self, roll: Option<Roll>, tap: Option<Tap>) -> Self {
        let wheel = TimeWheel {
            hour: self.hour,
            minute: self.minute,
            // What the wheel draws plays no part in the time it selects.
            clock: Clock::H24,
            key: WHEEL_KEY,
            icons: ArrowIcons {
                up: None,
                down: None,
            },
            pressed: None,
            roll,
        };
        let (hour, minute) = wheel.selected(tap);
        Self {
            hour,
            minute,
            ..self
        }
    }

    /// The draft at `from`'s time with `field`'s wheel rolled `rows` rows on, its own days kept,
    /// as a day tapped while a wheel settles stays tapped.
    fn rolled(self, from: Self, field: StepField, rows: i32) -> Self {
        let roll = Roll {
            field,
            offset: pitches(rows),
        };
        Self {
            days: self.days,
            ..from.selected(Some(roll), None)
        }
    }

    /// One arrow step, or a held arrow's hurried one.
    fn tap(&mut self, tap: Tap) {
        *self = self.selected(None, Some(tap));
    }
}

/// What a finger on the arrows or a wheel is doing, or a wheel settling after it lifted:
/// one at a time, as a new touch ends whatever the last one left going.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Hold(Hold),
    Swipe(Swipe),
    Settle(Settle),
}

/// An arrow held down, repeating.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hold {
    field: StepField,
    step: Step,
    since: Instant,
    repeats: u32,
}

/// A wheel easing onto a row after the finger left it, or after a tap on a row.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Settle {
    field: StepField,
    base: Draft,
    from: f32,
    to: f32,
    since: Instant,
    duration: Duration,
}

impl Settle {
    /// How far through the settle `now` is, 1 once it has arrived.
    fn progress(self, now: Instant) -> f32 {
        let t =
            now.saturating_duration_since(self.since).as_secs_f32() / self.duration.as_secs_f32();
        t.min(1.0)
    }

    /// How far up the wheel has moved from `base` at `now`.
    fn offset(self, now: Instant) -> f32 {
        let eased = apply_easing(Easing::EaseOutCubic, self.progress(now));
        self.from + (self.to - self.from) * eased
    }

    fn arrived(self, now: Instant) -> bool {
        self.progress(now) >= 1.0
    }
}

/// A finger on a field's wheel.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Swipe {
    field: StepField,
    /// Where the finger went down, in the wheel's own pixels.
    from_y: f32,
    /// The draft then.
    base: Draft,
    /// How far up the finger has moved since.
    travel: f32,
    grip: Grip,
    /// Where the finger was in the frame before, for the speed it lifts at.
    last: Sample,
    /// Its speed up, in px per second.
    speed: f32,
}

/// Whether a finger on a wheel has moved far enough to roll it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grip {
    /// Not yet: a lift taps the row under it.
    Resting,
    /// It rolls the wheel, and a lift lets it coast.
    Spinning,
}

/// Where a finger was on a wheel, and when.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    y: f32,
    at: Instant,
}

/// What the tray should do after the editor took a touch or an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Add the alarm (`id` is `None`) or move it to this time and these days;
    /// the editor waits once told by [`AlarmEditor::saving`].
    Save {
        id: Option<String>,
        hour: u32,
        minute: u32,
        days: Days,
    },
    /// Delete the alarm; the editor waits once told by [`AlarmEditor::deleting`].
    Delete(String),
    /// Close the editor, back to the list.
    Close,
}

/// What the editor is doing besides taking edits. A question takes every touch until it is
/// answered, and while a request is out to bmc no touch counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Editing,
    /// The last save failed, for this reason; the changes are kept.
    SaveFailed(Failure),
    Saving {
        since: Instant,
    },
    Deleting(DeleteQuestion),
    /// Asked when ✕ would drop changes.
    Discarding,
    /// Asked when Save would replace a change made elsewhere since the editor opened or last saved.
    Overwriting,
}

/// Whether the user changed anything on the editor, even if only to change it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    Untouched,
    Touched,
}

/// A save or a delete this editor sent, which only its own answer, under `serial`, settles.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Request {
    serial: u32,
    asked: Asked,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    /// The alarm as this draft.
    Save(Draft),
    Delete,
}

/// Where the delete question stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeleteQuestion {
    Asked,
    Sent { since: Instant },
    Failed(Failure),
}

/// The alarm on the wheels, which a list never moves:
/// it changes only by the user's hand, so nothing jumps under the finger.
#[derive(Debug, Clone, PartialEq)]
pub struct AlarmEditor {
    /// `None` for a new alarm.
    id: Option<String>,
    /// The alarm as stored when the editor opened, or when its own save went through.
    base: Draft,
    /// The alarm as bmc last listed it.
    stored: Draft,
    /// When the stored alarm rings next, as bmc worked it out; `None` while it is off.
    next_ring: Option<AlarmNextRing>,
    draft: Draft,
    edit: Edit,
    motion: Option<Motion>,
    mode: Mode,
    /// The last save or delete this editor sent.
    request: Option<Request>,
}

impl AlarmEditor {
    /// A new alarm, at 07:00, ringing once.
    #[must_use]
    pub fn new_alarm() -> Self {
        Self::open(
            None,
            Draft {
                hour: NEW_ALARM_HOUR,
                minute: 0,
                days: Days::empty(),
            },
            None,
        )
    }

    #[must_use]
    pub fn edit(alarm: &ListedAlarm) -> Self {
        Self::open(Some(alarm.id.clone()), draft_of(alarm), alarm.next_ring)
    }

    fn open(id: Option<String>, draft: Draft, next_ring: Option<AlarmNextRing>) -> Self {
        Self {
            id,
            base: draft,
            stored: draft,
            next_ring,
            draft,
            edit: Edit::Untouched,
            motion: None,
            mode: Mode::Editing,
            request: None,
        }
    }

    /// The [`Action::Save`] the editor asked for went out under `serial`: no touch counts until it is answered.
    pub fn saving(&mut self, serial: u32, now: Instant) {
        self.mode = Mode::Saving { since: now };
        self.request = Some(Request {
            serial,
            asked: Asked::Save(self.draft),
        });
    }

    /// The [`Action::Delete`] the editor asked for went out under `serial`.
    pub fn deleting(&mut self, serial: u32, now: Instant) {
        self.mode = Mode::Deleting(DeleteQuestion::Sent { since: now });
        self.request = Some(Request {
            serial,
            asked: Asked::Delete,
        });
    }

    fn hold(&self) -> Option<Hold> {
        match self.motion {
            Some(Motion::Hold(hold)) => Some(hold),
            Some(Motion::Swipe(_) | Motion::Settle(_)) | None => None,
        }
    }

    fn swipe(&self) -> Option<Swipe> {
        match self.motion {
            Some(Motion::Swipe(swipe)) => Some(swipe),
            Some(Motion::Hold(_) | Motion::Settle(_)) | None => None,
        }
    }

    /// Whether the draft is the stored alarm, so its listed ring is the draft's.
    fn draft_is_stored(&self) -> bool {
        self.draft == self.stored
    }

    /// Take the touches resolved for the next frame.
    pub fn on_touches(&mut self, touches: &TouchInput, now: Instant) -> Option<Action> {
        let before = self.draft;
        let action = self.take_touches(touches, now);
        if self.draft != before {
            self.edit = Edit::Touched;
        }
        action
    }

    fn save(&self) -> Action {
        Action::Save {
            id: self.id.clone(),
            hour: self.draft.hour,
            minute: self.draft.minute,
            days: self.draft.days,
        }
    }

    fn take_touches(&mut self, touches: &TouchInput, now: Instant) -> Option<Action> {
        match self.mode {
            Mode::Saving { .. } | Mode::Deleting(DeleteQuestion::Sent { .. }) => return None,
            Mode::Deleting(DeleteQuestion::Asked | DeleteQuestion::Failed(_)) => {
                return self.on_delete_question(touches);
            }
            Mode::Discarding => return self.on_discard_question(touches),
            Mode::Overwriting => return self.on_overwrite_question(touches),
            Mode::Editing | Mode::SaveFailed(_) => {}
        }
        self.advance_settle(now);
        let tapped = |key| touches.click(key).is_some();
        if self.on_arrows(touches, now) {
            // An arrow steps from wherever the wheel has got to.
            if !matches!(self.motion, Some(Motion::Hold(_))) {
                self.motion = None;
            }
            return None;
        }
        if self.on_wheels(touches, now) {
            return None;
        }
        let am = wheel_key(WheelPart::Period(Period::Am));
        let pm = wheel_key(WheelPart::Period(Period::Pm));
        if [CLOSE_KEY, SAVE_KEY, DELETE_KEY, &am, &pm]
            .into_iter()
            .any(tapped)
        {
            // What these act on is the row a settling wheel is on its way to.
            self.land_settle();
        }
        if tapped(CLOSE_KEY) {
            return match self.edit {
                Edit::Touched => {
                    self.mode = Mode::Discarding;
                    None
                }
                Edit::Untouched => Some(Action::Close),
            };
        }
        if tapped(SAVE_KEY) {
            if self.stored != self.base && self.stored != self.draft {
                self.mode = Mode::Overwriting;
                return None;
            }
            return Some(self.save());
        }
        if tapped(DELETE_KEY) {
            if self.id.is_none() {
                // Nothing saved yet: deleting a new alarm discards it, with nothing to ask about.
                return Some(Action::Close);
            }
            self.mode = Mode::Deleting(DeleteQuestion::Asked);
        } else if let Some((period, _)) = [(Period::Am, &am), (Period::Pm, &pm)]
            .into_iter()
            .find(|(_, key)| tapped(key))
        {
            self.draft = self
                .draft
                .selected(None, Some(Tap::Once(WheelPart::Period(period))));
        } else if let Some(day) = Weekday::ALL.into_iter().find(|day| tapped(day_key(*day))) {
            self.draft.toggle(day);
        }
        None
    }

    /// Steps on a tapped arrow, and keeps stepping while one is held,
    /// returning whether the arrows took the touches.
    fn on_arrows(&mut self, touches: &TouchInput, now: Instant) -> bool {
        let held = ARROWS
            .into_iter()
            .find(|arrow| touches.held(&wheel_key(WheelPart::Arrow(*arrow))).is_some());
        match (held, self.hold()) {
            (Some(Arrow { field, step }), Some(hold))
                if hold.field == field && hold.step == step =>
            {
                self.repeat_due(now);
            }
            (Some(arrow @ Arrow { field, step }), _) => {
                self.draft.tap(Tap::Once(WheelPart::Arrow(arrow)));
                self.motion = Some(Motion::Hold(Hold {
                    field,
                    step,
                    since: now,
                    repeats: 0,
                }));
            }
            // The lift that ends a hold clicks its arrow, which stepped already.
            (None, Some(_)) => self.motion = None,
            (None, None) => {
                let Some(arrow) = ARROWS.into_iter().find(|arrow| {
                    touches
                        .click(&wheel_key(WheelPart::Arrow(*arrow)))
                        .is_some()
                }) else {
                    return false;
                };
                self.draft.tap(Tap::Once(WheelPart::Arrow(arrow)));
            }
        }
        true
    }

    /// The repeats a held arrow owes by `now`.
    fn repeat_due(&mut self, now: Instant) {
        let Some(Motion::Hold(hold)) = self.motion.as_mut() else {
            return;
        };
        let Some(past) = now.checked_duration_since(hold.since + HOLD_DELAY) else {
            return;
        };
        let due = 1 + u32::try_from(past.as_millis().div_euclid(REPEAT_EVERY.as_millis()))
            .unwrap_or(u32::MAX);
        while hold.repeats < due {
            hold.repeats += 1;
            let arrow = Arrow {
                field: hold.field,
                step: hold.step,
            };
            self.draft.tap(if hold.repeats > FIVES_AFTER {
                Tap::Fives(arrow)
            } else {
                Tap::Once(WheelPart::Arrow(arrow))
            });
        }
    }

    /// Moves a wheel under a finger dragging it, lets it coast and settle when the finger lifts,
    /// and scrolls one to a row tapped above or below its value;
    /// returns whether the wheels took the touches.
    fn on_wheels(&mut self, touches: &TouchInput, now: Instant) -> bool {
        let held = FIELDS.into_iter().find_map(|field| {
            touches
                .held(&wheel_key(WheelPart::Wheel(field)))
                .map(|hit| (field, hit.y))
        });
        if let Some((field, y)) = held {
            // The other wheel, still settling, lands on its row rather than stop between two.
            if matches!(self.motion, Some(Motion::Settle(settle)) if settle.field != field) {
                self.land_settle();
            }
            let swipe = match self.motion {
                Some(Motion::Swipe(swipe)) if swipe.field == field => swipe,
                // A finger on a coasting wheel stops it where it is, its offset kept,
                // and lifting it unmoved settles on the nearest row rather than tapping one.
                Some(Motion::Settle(settle)) if settle.field == field => {
                    let travel = settle.offset(now);
                    Swipe {
                        field,
                        from_y: y + travel,
                        base: settle.base,
                        travel,
                        grip: Grip::Spinning,
                        last: Sample { y, at: now },
                        speed: 0.0,
                    }
                }
                Some(Motion::Swipe(_) | Motion::Settle(_) | Motion::Hold(_)) | None => Swipe {
                    field,
                    from_y: y,
                    base: self.draft,
                    travel: 0.0,
                    grip: Grip::Resting,
                    last: Sample { y, at: now },
                    speed: 0.0,
                },
            };
            let travel = swipe.from_y - y;
            let grip = if travel.abs() >= SWIPE_STARTS_AT {
                Grip::Spinning
            } else {
                swipe.grip
            };
            let elapsed = now.saturating_duration_since(swipe.last.at);
            let (last, speed) = if elapsed >= SPEED_SAMPLE_MIN {
                (
                    Sample { y, at: now },
                    (swipe.last.y - y) / elapsed.as_secs_f32(),
                )
            } else {
                (swipe.last, swipe.speed)
            };
            if grip == Grip::Spinning {
                self.draft = self.draft.rolled(swipe.base, field, rows_for(travel));
            }
            self.motion = Some(Motion::Swipe(Swipe {
                travel,
                grip,
                last,
                speed,
                ..swipe
            }));
            return true;
        }
        if let Some(swipe) = self.swipe() {
            let target = if swipe.grip == Grip::Spinning {
                let max_coast = MAX_COAST_ROWS * ROW_PITCH;
                let rested = now.saturating_duration_since(swipe.last.at) > SPEED_STALE_AFTER;
                let speed = if rested { 0.0 } else { swipe.speed };
                let coast = (speed * COAST).clamp(-max_coast, max_coast);
                pitches(rows_for(swipe.travel + coast))
            } else {
                // A finger that rested and lifted tapped the row under it.
                pitches(rows_for(swipe.from_y - WHEEL_HEIGHT / 2.0))
            };
            self.settle_towards(swipe.field, swipe.base, swipe.travel, target, now);
            return true;
        }
        let tapped = FIELDS.into_iter().find_map(|field| {
            touches
                .click(&wheel_key(WheelPart::Wheel(field)))
                .map(|hit| (field, hit.y))
        });
        let Some((field, y)) = tapped else {
            return false;
        };
        let target = pitches(rows_for(y - WHEEL_HEIGHT / 2.0));
        self.settle_towards(field, self.draft, 0.0, target, now);
        true
    }

    fn settle_towards(&mut self, field: StepField, base: Draft, from: f32, to: f32, now: Instant) {
        let rows = ((to - from) / ROW_PITCH).abs();
        let millis = (SETTLE_MS + SETTLE_MS_PER_ROW * rows).min(SETTLE_MS_MAX);
        self.motion = Some(Motion::Settle(Settle {
            field,
            base,
            from,
            to,
            since: now,
            duration: Duration::from_secs_f32(millis / 1_000.0),
        }));
        self.advance_settle(now);
    }

    /// Puts a settling wheel on the row it is on its way to at once.
    fn land_settle(&mut self) {
        if let Some(Motion::Settle(settle)) = self.motion {
            self.motion = None;
            self.draft = self
                .draft
                .rolled(settle.base, settle.field, rows_for(settle.to));
        }
    }

    /// Moves a settling wheel on to `now`, and lets it go once it has arrived.
    fn advance_settle(&mut self, now: Instant) {
        let Some(Motion::Settle(settle)) = self.motion else {
            return;
        };
        self.draft = self
            .draft
            .rolled(settle.base, settle.field, rows_for(settle.offset(now)));
        if settle.arrived(now) {
            self.motion = None;
        }
    }

    fn on_delete_question(&mut self, touches: &TouchInput) -> Option<Action> {
        if touches.click(CONFIRM_CANCEL_KEY).is_some()
            || touches.click(CONFIRM_OUTSIDE_KEY).is_some()
        {
            self.mode = Mode::Editing;
            return None;
        }
        if touches.click(CONFIRM_DELETE_KEY).is_some() {
            // Only an alarm that exists is asked about: a new one's trash discards it at once.
            let id = self.id.clone()?;
            return Some(Action::Delete(id));
        }
        None
    }

    fn on_discard_question(&mut self, touches: &TouchInput) -> Option<Action> {
        if touches.click(DISCARD_KEY).is_some() {
            return Some(Action::Close);
        }
        if touches.click(DISCARD_KEEP_KEY).is_some() || touches.click(DISCARD_OUTSIDE_KEY).is_some()
        {
            self.mode = Mode::Editing;
        }
        None
    }

    fn on_overwrite_question(&mut self, touches: &TouchInput) -> Option<Action> {
        if touches.click(OVERWRITE_KEY).is_some() {
            self.mode = Mode::Editing;
            return Some(self.save());
        }
        if touches.click(OVERWRITE_KEEP_KEY).is_some()
            || touches.click(OVERWRITE_OUTSIDE_KEY).is_some()
        {
            self.mode = Mode::Editing;
        }
        None
    }

    /// Take a new alarm list: the stored alarm and its ring follow it, the draft stays as it is,
    /// and the alarm vanishing closes the editor.
    pub fn on_alarms(&mut self, alarms: &[ListedAlarm]) -> Option<Action> {
        let id = self.id.as_deref()?;
        let Some(alarm) = alarms.iter().find(|alarm| alarm.id == id) else {
            return Some(Action::Close);
        };
        self.stored = draft_of(alarm);
        self.next_ring = alarm.next_ring;
        None
    }

    /// Take the answer to the request sent under `serial`, `None` when it is done.
    /// Only the last request this editor sent counts.
    pub fn on_result(&mut self, serial: u32, failure: Option<Failure>) -> Option<Action> {
        let request = self.request.filter(|request| request.serial == serial)?;
        match (request.asked, failure) {
            (Asked::Delete, None) => Some(Action::Close),
            (Asked::Delete, Some(failure)) => {
                if let Mode::Deleting(DeleteQuestion::Sent { .. } | DeleteQuestion::Failed(_)) =
                    self.mode
                {
                    self.mode = Mode::Deleting(DeleteQuestion::Failed(failure));
                }
                None
            }
            (Asked::Save(_), Some(failure)) => {
                if let Mode::Saving { .. } | Mode::SaveFailed(_) = self.mode {
                    self.mode = Mode::SaveFailed(failure);
                }
                None
            }
            (Asked::Save(stored), None) => self.saved(stored),
        }
    }

    /// bmc stored `stored`, even if only after the save timed out: the editor closes
    /// once nothing has changed since, and otherwise keeps the changes over the alarm as stored.
    fn saved(&mut self, stored: Draft) -> Option<Action> {
        self.request = None;
        // bmc listed the saved alarm before answering, and `stored` may already hold a later edit.
        self.base = stored;
        let unchanged_since = self.draft == stored;
        match self.mode {
            Mode::Saving { .. } | Mode::SaveFailed(_) | Mode::Editing if unchanged_since => {
                Some(Action::Close)
            }
            Mode::Saving { .. } | Mode::SaveFailed(_) => {
                self.mode = Mode::Editing;
                None
            }
            Mode::Editing | Mode::Deleting(_) | Mode::Discarding | Mode::Overwriting => None,
        }
    }

    /// The draft, when the ring bmc listed is not its own or is over, so bmc has to be asked.
    #[must_use]
    pub fn draft_without_ring(&self, wall: SystemTime) -> Option<Draft> {
        let listed = self.draft_is_stored() && self.next_ring.is_some_and(|ring| ring.utc > wall);
        (!listed).then_some(self.draft)
    }

    /// Whether the answer to the request sent under `serial` would settle this editor.
    #[must_use]
    pub fn awaits(&self, serial: u32) -> bool {
        self.request.is_some_and(|request| request.serial == serial)
    }

    /// What the editor shows at `now`.
    #[must_use]
    pub fn view(&self, now: Instant) -> EditorView {
        let sent = |since: Instant| {
            if now >= since + PENDING_SHOWS_AFTER {
                RequestView::Pending
            } else {
                RequestView::Idle
            }
        };
        let save = match self.mode {
            Mode::Saving { since } => sent(since),
            Mode::SaveFailed(failure) => RequestView::Failed(failure),
            Mode::Editing | Mode::Deleting(_) | Mode::Discarding | Mode::Overwriting => {
                RequestView::Idle
            }
        };
        let question = match self.mode {
            Mode::Deleting(question) => Some(QuestionView::Delete(match question {
                DeleteQuestion::Asked => RequestView::Idle,
                DeleteQuestion::Sent { since } => sent(since),
                DeleteQuestion::Failed(failure) => RequestView::Failed(failure),
            })),
            Mode::Discarding => Some(QuestionView::Discard),
            Mode::Overwriting => Some(QuestionView::Overwrite),
            Mode::Editing | Mode::SaveFailed(_) | Mode::Saving { .. } => None,
        };
        EditorView {
            kind: match self.id {
                Some(_) => EditorKind::Existing,
                None => EditorKind::New,
            },
            draft: self.draft,
            next_ring: self.next_ring.filter(|_| self.draft_is_stored()),
            save,
            question,
            pressed: self.hold().map(|hold| Arrow {
                field: hold.field,
                step: hold.step,
            }),
            roll: self.roll(now),
        }
    }

    /// How far off its value the field under the finger, or settling, has rolled.
    fn roll(&self, now: Instant) -> Option<Roll> {
        let (field, travel) = match self.motion {
            Some(Motion::Swipe(swipe)) if swipe.grip == Grip::Spinning => {
                (swipe.field, swipe.travel)
            }
            Some(Motion::Settle(settle)) => (settle.field, settle.offset(now)),
            Some(Motion::Swipe(_) | Motion::Hold(_)) | None => return None,
        };
        Some(Roll {
            field,
            offset: split_roll(travel).1,
        })
    }

    /// When the editor next looks different with no touch or answer: now while a wheel settles,
    /// at a held arrow's next repeat, or when a request's pending label shows.
    #[must_use]
    pub fn next_frame(&self, now: Instant) -> Option<Instant> {
        if matches!(self.motion, Some(Motion::Settle(_))) {
            return Some(now);
        }
        if let Some(hold) = self.hold() {
            return Some(hold.since + HOLD_DELAY + REPEAT_EVERY * hold.repeats);
        }
        match self.mode {
            Mode::Saving { since } | Mode::Deleting(DeleteQuestion::Sent { since })
                if now < since + PENDING_SHOWS_AFTER =>
            {
                Some(since + PENDING_SHOWS_AFTER)
            }
            Mode::Editing
            | Mode::SaveFailed(_)
            | Mode::Saving { .. }
            | Mode::Deleting(_)
            | Mode::Discarding
            | Mode::Overwriting => None,
        }
    }
}

fn draft_of(alarm: &ListedAlarm) -> Draft {
    Draft {
        hour: alarm.hour,
        minute: alarm.minute,
        days: alarm.days,
    }
}

/// The whole rows a wheel's `travel` px up has passed, counted as the wheel counts them.
fn rows_for(travel: f32) -> i32 {
    split_roll(travel).0
}

/// `rows` wheel rows, in px.
fn pitches(rows: i32) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a few dozen rows")]
    let rows = rows as f32;
    rows * ROW_PITCH
}

#[cfg(test)]
mod tests;
