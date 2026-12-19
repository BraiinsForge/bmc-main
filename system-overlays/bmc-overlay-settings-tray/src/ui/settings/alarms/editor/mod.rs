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

//! The alarm editor, a full-screen page over the alarm list, and the questions it asks before
//! deleting the alarm or dropping changes.
//!
//! A full-screen page rather than a dialog over the list: on the Deck, every change inside a dialog
//! repaints the page and the panel under it, which kept the time picker far behind the finger.

use bmc_forge_ui::day_chips::{DayChip, DayChips};
use bmc_forge_ui::dialog::{DialogBody, Viewport};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::spacing::SCREEN_MARGIN;
use bmc_forge_ui::time_wheel::{Arrow, ArrowIcons, Clock, Period, Periods, Roll, WheelPart};
use bmc_forge_ui::{Availability, Dialog, IconButton, PillButton, TimeWheel, Toggle, TypeRole};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{
    CrossAlign, Justify, Node, Span, TextOverflow, ViewportShape, col, props, row, text,
};

use bmc_system_overlay::{AlarmNextRing, RingKind};

use super::super::clock::{HourFormat, Weekday, duration_label, weekday_label};
use super::super::{RequestView, SettingsScreen};
use super::Failure;
use crate::alarm_editor::Draft;

#[cfg(test)]
mod tests;

/// The time wheel's key, which each of its parts' keys is made from.
pub const WHEEL_KEY: &str = "alarm_editor_time";

#[must_use]
pub fn wheel_key(part: WheelPart) -> String {
    part.key(WHEEL_KEY)
}

/// The time wheel's part keys spelled out, for tests that touch them by name.
#[cfg(test)]
pub mod wheel_keys {
    pub const HOUR_KEY: &str = "alarm_editor_time.hour";
    pub const MINUTE_KEY: &str = "alarm_editor_time.minute";
    pub const HOUR_UP_KEY: &str = "alarm_editor_time.hour.up";
    pub const HOUR_DOWN_KEY: &str = "alarm_editor_time.hour.down";
    pub const MINUTE_UP_KEY: &str = "alarm_editor_time.minute.up";
    pub const MINUTE_DOWN_KEY: &str = "alarm_editor_time.minute.down";
    pub const AM_KEY: &str = "alarm_editor_time.am";
    pub const PM_KEY: &str = "alarm_editor_time.pm";

    #[test]
    fn the_spelled_out_keys_are_the_wheels_own() {
        use bmc_forge_ui::time_wheel::{Arrow, Period, Step, StepField, WheelPart};

        use super::wheel_key;
        let arrow = |field, step| WheelPart::Arrow(Arrow { field, step });
        for (spelled, part) in [
            (HOUR_KEY, WheelPart::Wheel(StepField::Hour)),
            (MINUTE_KEY, WheelPart::Wheel(StepField::Minute)),
            (HOUR_UP_KEY, arrow(StepField::Hour, Step::Up)),
            (HOUR_DOWN_KEY, arrow(StepField::Hour, Step::Down)),
            (MINUTE_UP_KEY, arrow(StepField::Minute, Step::Up)),
            (MINUTE_DOWN_KEY, arrow(StepField::Minute, Step::Down)),
            (AM_KEY, WheelPart::Period(Period::Am)),
            (PM_KEY, WheelPart::Period(Period::Pm)),
        ] {
            assert_eq!(spelled, wheel_key(part));
        }
    }
}

/// The ✕ that goes back to the list, asking "Discard changes?" first once the draft was touched.
pub const CLOSE_KEY: &str = "alarm_editor_close";
pub const SAVE_KEY: &str = "alarm_editor_save";
pub const DELETE_KEY: &str = "alarm_editor_delete";
pub const CONFIRM_CANCEL_KEY: &str = "alarm_delete_cancel";
pub const CONFIRM_DELETE_KEY: &str = "alarm_delete_confirm";
/// A tap beside the delete confirmation, which cancels it.
pub const CONFIRM_OUTSIDE_KEY: &str = "alarm_delete_outside";
/// Back to editing from the question ✕ asks when there are changes.
pub const DISCARD_KEEP_KEY: &str = "alarm_discard_keep";
pub const DISCARD_KEY: &str = "alarm_discard_confirm";
/// A tap beside the discard question, which keeps editing.
pub const DISCARD_OUTSIDE_KEY: &str = "alarm_discard_outside";
/// Back to editing from the question Save asks when the alarm was changed elsewhere.
pub const OVERWRITE_KEEP_KEY: &str = "alarm_overwrite_keep";
pub const OVERWRITE_KEY: &str = "alarm_overwrite_confirm";
/// A tap beside the overwrite question, which keeps editing.
pub const OVERWRITE_OUTSIDE_KEY: &str = "alarm_overwrite_outside";

const TITLE_GAP: f32 = 20.0;
const ACTION_GAP: f32 = 12.0;
/// Between the time and the days, so the two read as one group under the bar.
const GROUP_GAP: f32 = 96.0;
const LABEL_GAP: f32 = 16.0;

/// The key of `day`'s chip.
#[must_use]
pub fn day_key(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "alarm_editor_monday",
        Weekday::Tuesday => "alarm_editor_tuesday",
        Weekday::Wednesday => "alarm_editor_wednesday",
        Weekday::Thursday => "alarm_editor_thursday",
        Weekday::Friday => "alarm_editor_friday",
        Weekday::Saturday => "alarm_editor_saturday",
        Weekday::Sunday => "alarm_editor_sunday",
    }
}

/// Whether `key` is one of the editor's controls that answer a press with a ripple.
/// The arrows light up while held instead.
#[must_use]
pub fn ripples(key: &str) -> bool {
    [Period::Am, Period::Pm]
        .into_iter()
        .any(|period| wheel_key(WheelPart::Period(period)) == key)
        || [
            CLOSE_KEY,
            SAVE_KEY,
            DELETE_KEY,
            CONFIRM_CANCEL_KEY,
            CONFIRM_DELETE_KEY,
            DISCARD_KEEP_KEY,
            DISCARD_KEY,
            OVERWRITE_KEEP_KEY,
            OVERWRITE_KEY,
        ]
        .contains(&key)
        || Weekday::ALL.into_iter().any(|day| day_key(day) == key)
}

/// Why a save failed, under the day chips; a new alarm says it was not added.
fn save_failure(intl: &Intl, failure: Failure, kind: EditorKind) -> String {
    match (failure, kind) {
        (Failure::NotSaved, _) => format_message!(
            intl,
            default_message: "Couldn't store the alarm",
            description: "Alarm editor, under the day chips after saving failed because the Deck could not store the alarm; the changes are kept",
        ),
        (Failure::NotScheduled, _) => format_message!(
            intl,
            default_message: "Couldn't set the alarm to ring",
            description: "Alarm editor, under the day chips after saving failed because the Deck could not set the alarm to ring; the changes are kept",
        ),
        (Failure::TooLong, EditorKind::Existing) => format_message!(
            intl,
            default_message: "Saving took too long",
            description: "Alarm editor, under the day chips after the Deck did not answer the save in time; the changes are kept and may still have been saved",
        ),
        (Failure::TooLong, EditorKind::New) => format_message!(
            intl,
            default_message: "Adding took too long",
            description: "Alarm editor on a new alarm, under the day chips after the Deck did not answer in time; the alarm was not added, and can be saved again",
        ),
        (Failure::Other, EditorKind::Existing) => format_message!(
            intl,
            default_message: "Couldn't save the alarm",
            description: "Alarm editor, under the day chips after saving the alarm failed; the changes are kept",
        ),
        (Failure::Other, EditorKind::New) => format_message!(
            intl,
            default_message: "Couldn't add the alarm",
            description: "Alarm editor on a new alarm, under the day chips after adding the alarm failed; the editor stays open",
        ),
    }
}

/// Why a delete failed, in place of the question's explanation.
fn delete_failure(intl: &Intl, failure: Failure) -> String {
    match failure {
        Failure::NotSaved => format_message!(
            intl,
            default_message: "Couldn't store the change. Try again.",
            description: "Asked before an alarm is deleted, in place of the question's explanation after deleting failed because the Deck could not store the change",
        ),
        Failure::NotScheduled => format_message!(
            intl,
            default_message: "Couldn't take the alarm off. Try again.",
            description: "Asked before an alarm is deleted, in place of the question's explanation after deleting failed because the Deck could not stop the alarm from ringing",
        ),
        Failure::TooLong => format_message!(
            intl,
            default_message: "Deleting took too long. Try again.",
            description: "Asked before an alarm is deleted, in place of the question's explanation after the Deck did not answer in time; the alarm may still have been deleted",
        ),
        Failure::Other => format_message!(
            intl,
            default_message: "Couldn't delete the alarm. Try again.",
            description: "Asked before an alarm is deleted, in place of the question's explanation after deleting it failed",
        ),
    }
}

/// A question open over the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionView {
    /// Asked before the alarm is deleted, with where the delete has got to.
    Delete(RequestView<Failure>),
    /// Asked when ✕ would drop changes.
    Discard,
    /// Asked when Save would replace a change made elsewhere since the editor opened or last saved.
    Overwrite,
}

/// Whether the editor makes a new alarm or changes one that exists, which may be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorKind {
    New,
    Existing,
}

/// An open editor: the draft, the arrow held or the wheel rolling, and what is waiting.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorView {
    pub kind: EditorKind,
    pub draft: Draft,
    /// When the stored alarm rings next, as bmc worked it out, while the draft is that alarm.
    pub next_ring: Option<AlarmNextRing>,
    pub save: RequestView<Failure>,
    pub question: Option<QuestionView>,
    pub pressed: Option<Arrow>,
    pub roll: Option<Roll>,
}

/// The editor's page, with the question it asks over it while one is open.
pub(in crate::ui::settings) fn page(screen: &SettingsScreen<'_>, editor: &EditorView) -> Node {
    let page = col(
        props!(
            width: screen.width,
            height: screen.height,
            padding: SCREEN_MARGIN,
            gap: SCREEN_MARGIN,
            background: screen.theme.scheme.surface,
        ),
        [top_bar(screen, editor), body(screen, editor)],
    );
    match editor.question {
        Some(QuestionView::Delete(delete)) => confirmation(screen, delete, page),
        Some(QuestionView::Discard) => discard_question(screen, editor.kind, page),
        Some(QuestionView::Overwrite) => overwrite_question(screen, page),
        None => page,
    }
}

/// ✕ to drop the changes, the title and how long until the alarm rings, and Delete and Save at the end.
fn top_bar(screen: &SettingsScreen<'_>, editor: &EditorView) -> Node {
    let intl = screen.intl;
    let scheme = &screen.theme.scheme;
    let title = if editor.kind == EditorKind::Existing {
        format_message!(
            intl,
            default_message: "Edit alarm",
            description: "Alarm editor, its title while it changes an alarm that exists",
        )
    } else {
        format_message!(
            intl,
            default_message: "New alarm",
            description: "Alarm editor, its title while it makes a new alarm",
        )
    };
    let (save, saving) = if editor.kind == EditorKind::Existing {
        (
            format_message!(
                intl,
                default_message: "Save",
                description: "Alarm editor, the button that saves the changes to an alarm",
            ),
            format_message!(
                intl,
                default_message: "Saving…",
                description: "Alarm editor, the Save button while the Deck saves the alarm",
            ),
        )
    } else {
        (
            format_message!(
                intl,
                default_message: "Add",
                description: "Alarm editor on a new alarm, the button that adds the alarm",
            ),
            format_message!(
                intl,
                default_message: "Adding…",
                description: "Alarm editor on a new alarm, the Add button while the Deck adds the alarm",
            ),
        )
    };
    let icon_button = |icon, key| {
        IconButton {
            icon,
            availability: Availability::Enabled,
            ripple: screen.ripple(key),
            key,
        }
        .view(screen.theme)
    };
    let mut summary_style = TypeRole::BODY_SMALL.style(scheme.on_surface_variant);
    summary_style.text_overflow = TextOverflow::Ellipsis;
    let mut parts = vec![
        icon_button(screen.icons.close, CLOSE_KEY),
        spacer_of(TITLE_GAP),
        TypeRole::HEADLINE.cap_centred(
            props!(),
            text(title, TypeRole::HEADLINE.style(scheme.on_surface)),
        ),
        spacer_of(TITLE_GAP),
        TypeRole::BODY_SMALL.cap_centred(
            props!(flex: 1),
            Node::Paragraph {
                props: props!(),
                base_style: summary_style,
                spans: vec![Span::plain(summary(screen, editor).unwrap_or_default())],
            },
        ),
    ];
    // On a new alarm it discards the draft, with nothing saved to ask about.
    parts.push(icon_button(screen.icons.delete, DELETE_KEY));
    parts.push(spacer_of(ACTION_GAP));
    parts.push(
        PillButton {
            emphasis: Emphasis::Filled,
            pending: (editor.save == RequestView::Pending).then_some(saving.as_str()),
            ripple: screen.ripple(SAVE_KEY),
            ..PillButton::new(&save, SAVE_KEY)
        }
        .view(screen.theme),
    );
    row(
        props!(width: screen.width - 2.0 * SCREEN_MARGIN, cross_align: CrossAlign::Center),
        parts,
    )
}

fn spacer_of(width: f32) -> Node {
    col(props!(width: width), [])
}

/// The time and the days side by side, centred as one group under the bar.
fn body(screen: &SettingsScreen<'_>, editor: &EditorView) -> Node {
    let theme = screen.theme;
    let (am, pm) = periods(screen.intl);
    let clock = match screen.alarms.clock {
        HourFormat::H24 => Clock::H24,
        HourFormat::H12 => Clock::H12(Periods { am: &am, pm: &pm }),
    };
    let time = TimeWheel {
        hour: editor.draft.hour,
        minute: editor.draft.minute,
        clock,
        key: WHEEL_KEY,
        icons: ArrowIcons {
            up: screen.icons.chevron_up,
            down: screen.icons.chevron_down,
        },
        pressed: editor.pressed,
        roll: editor.roll,
    }
    .view(theme);
    let repeat = format_message!(
        screen.intl,
        default_message: "Repeat",
        description: "Alarm editor, the label over the day chips that pick the days the alarm rings on",
    );
    let failure = match editor.save {
        RequestView::Failed(failure) => Some(text(
            save_failure(screen.intl, failure, editor.kind),
            TypeRole::BODY_SMALL.style(theme.scheme.on_surface),
        )),
        RequestView::Idle | RequestView::Pending => None,
    };
    let days = col(
        props!(gap: LABEL_GAP),
        [
            text(
                repeat,
                TypeRole::BODY_SMALL.style(theme.scheme.on_surface_variant),
            ),
            day_chips(screen, editor),
        ]
        .into_iter()
        .chain(failure),
    );
    row(
        props!(
            flex: 1,
            width: screen.width - 2.0 * SCREEN_MARGIN,
            cross_align: CrossAlign::Center,
            justify_content: Justify::Center,
        ),
        [time, spacer_of(GROUP_GAP), days],
    )
}

/// The days in the order the locale's week runs.
fn day_chips(screen: &SettingsScreen<'_>, editor: &EditorView) -> Node {
    let week = Weekday::week_from(screen.alarms.first_day);
    let labels = week.map(|day| weekday_label(screen.intl, day));
    DayChips {
        days: std::array::from_fn(|index| DayChip {
            label: &labels[index],
            state: Toggle::from(editor.draft.days.contains(week[index].day())),
            key: day_key(week[index]),
            ripple: screen.ripple(day_key(week[index])),
        }),
    }
    .view(screen.theme)
}

/// "AM" and "PM", as the time labels the halves of the day.
fn periods(intl: &Intl) -> (String, String) {
    (
        format_message!(
            intl,
            default_message: "AM",
            description: "Alarm editor on a 12-hour clock, the button that sets the time before noon",
        ),
        format_message!(
            intl,
            default_message: "PM",
            description: "Alarm editor on a 12-hour clock, the button that sets the time from noon",
        ),
    )
}

/// How long until the draft rings: the listed ring, a snooze included, while the draft is the alarm
/// as saved, and otherwise the one bmc worked out for the draft, `None` until that arrives.
fn summary(screen: &SettingsScreen<'_>, editor: &EditorView) -> Option<String> {
    let intl = screen.intl;
    let now = screen.alarms.now;
    let draft = editor.draft;
    let known = editor
        .next_ring
        .and_then(|ring| Some((ring, super::minutes_until(ring.utc, now)?)));
    let minutes = match known {
        Some((ring, _)) if ring.kind == RingKind::Snoozed => {
            return super::next_ring(intl, ring, now);
        }
        Some((_, minutes)) => minutes,
        None => super::minutes_until(screen.alarms.draft_ring?, now)?,
    };
    let duration = duration_label(intl, minutes);
    Some(if draft.rings_once() {
        format_message!(
            intl,
            default_message: "Rings once, in {duration}",
            description: "Alarm editor, beside its title for an alarm on no day of the week, which rings once; duration is how long until then, such as 9h 30m",
            values: { duration: duration },
        )
    } else {
        format_message!(
            intl,
            default_message: "Rings in {duration}",
            description: "Alarm editor, beside its title: how long until the alarm rings next, such as 9h 30m",
            values: { duration: duration },
        )
    })
}

/// The question over the editor before an alarm is deleted.
/// It names no time or days: deleting takes the alarm whichever version the wheels show.
fn confirmation(
    screen: &SettingsScreen<'_>,
    delete_view: RequestView<Failure>,
    page: Node,
) -> Node {
    let intl = screen.intl;
    let viewport = Viewport {
        width: screen.width,
        height: screen.height,
        shape: ViewportShape::Rectangular,
    };
    let title = format_message!(
        intl,
        default_message: "Delete alarm?",
        description: "Asked before an alarm is deleted from the alarm editor, the question",
    );
    let body = match delete_view {
        RequestView::Failed(failure) => delete_failure(intl, failure),
        RequestView::Idle | RequestView::Pending => format_message!(
            intl,
            default_message: "This can't be undone.",
            description: "Asked before an alarm is deleted, under the question",
        ),
    };
    let cancel = format_message!(
        intl,
        default_message: "Cancel",
        description: "Asked before an alarm is deleted, the button that keeps the alarm and goes back to editing it",
    );
    let delete = format_message!(
        intl,
        default_message: "Delete",
        description: "Asked before an alarm is deleted, the button that deletes it",
    );
    let deleting = format_message!(
        intl,
        default_message: "Deleting…",
        description: "Asked before an alarm is deleted, the Delete button while the Deck deletes the alarm",
    );
    Dialog {
        title: Some(&title),
        body: DialogBody::Text(&body),
        key: "alarm_delete",
        leading: None,
        actions: vec![
            PillButton {
                ripple: screen.ripple(CONFIRM_CANCEL_KEY),
                ..PillButton::new(&cancel, CONFIRM_CANCEL_KEY)
            },
            PillButton {
                emphasis: Emphasis::Filled,
                pending: (delete_view == RequestView::Pending).then_some(deleting.as_str()),
                ripple: screen.ripple(CONFIRM_DELETE_KEY),
                ..PillButton::new(&delete, CONFIRM_DELETE_KEY)
            },
        ],
        outside_key: Some(CONFIRM_OUTSIDE_KEY),
    }
    .view(screen.theme, page, viewport)
}

/// The question ✕ asks before it drops changes to the alarm, or a new one.
fn discard_question(screen: &SettingsScreen<'_>, kind: EditorKind, page: Node) -> Node {
    let intl = screen.intl;
    let viewport = Viewport {
        width: screen.width,
        height: screen.height,
        shape: ViewportShape::Rectangular,
    };
    let title = format_message!(
        intl,
        default_message: "Discard changes?",
        description: "Asked when the alarm editor is closed with changes not saved yet",
    );
    let body = if kind == EditorKind::Existing {
        format_message!(
            intl,
            default_message: "The alarm stays as it was.",
            description: "Asked when the alarm editor is closed with changes to an alarm not saved yet, under the question",
        )
    } else {
        format_message!(
            intl,
            default_message: "The new alarm won't be added.",
            description: "Asked when the alarm editor is closed on a new alarm that is not saved yet, under the question",
        )
    };
    let keep = format_message!(
        intl,
        default_message: "Keep editing",
        description: "Asked when the alarm editor is closed with changes not saved yet, the button that goes back to editing",
    );
    let discard = format_message!(
        intl,
        default_message: "Discard",
        description: "Asked when the alarm editor is closed with changes not saved yet, the button that drops the changes and closes the editor",
    );
    Dialog {
        title: Some(&title),
        body: DialogBody::Text(&body),
        key: "alarm_discard",
        leading: None,
        actions: vec![
            PillButton {
                ripple: screen.ripple(DISCARD_KEEP_KEY),
                ..PillButton::new(&keep, DISCARD_KEEP_KEY)
            },
            PillButton {
                emphasis: Emphasis::Filled,
                ripple: screen.ripple(DISCARD_KEY),
                ..PillButton::new(&discard, DISCARD_KEY)
            },
        ],
        outside_key: Some(DISCARD_OUTSIDE_KEY),
    }
    .view(screen.theme, page, viewport)
}

/// The question Save asks when the alarm was changed elsewhere while the user edited it.
fn overwrite_question(screen: &SettingsScreen<'_>, page: Node) -> Node {
    let intl = screen.intl;
    let viewport = Viewport {
        width: screen.width,
        height: screen.height,
        shape: ViewportShape::Rectangular,
    };
    let title = format_message!(
        intl,
        default_message: "Save anyway?",
        description: "Asked when Save is tapped in the alarm editor after the alarm was changed in the web app since the editor opened, the question",
    );
    let body = format_message!(
        intl,
        default_message: "This alarm was changed in the web app while you were editing it.",
        description: "Asked when Save is tapped in the alarm editor after the alarm was changed in the web app since the editor opened, under the question; saving replaces that change",
    );
    let keep = format_message!(
        intl,
        default_message: "Keep editing",
        description: "Asked when Save would replace a change made in the web app, the button that goes back to editing without saving",
    );
    let save = format_message!(
        intl,
        default_message: "Save",
        description: "Asked when Save would replace a change made in the web app, the button that saves the alarm over that change",
    );
    Dialog {
        title: Some(&title),
        body: DialogBody::Text(&body),
        key: "alarm_overwrite",
        leading: None,
        actions: vec![
            PillButton {
                ripple: screen.ripple(OVERWRITE_KEEP_KEY),
                ..PillButton::new(&keep, OVERWRITE_KEEP_KEY)
            },
            PillButton {
                emphasis: Emphasis::Filled,
                ripple: screen.ripple(OVERWRITE_KEY),
                ..PillButton::new(&save, OVERWRITE_KEY)
            },
        ],
        outside_key: Some(OVERWRITE_OUTSIDE_KEY),
    }
    .view(screen.theme, page, viewport)
}
