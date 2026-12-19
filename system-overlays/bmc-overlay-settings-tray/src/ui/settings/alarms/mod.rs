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

//! Settings › Alarms: the alarm list, and the editor over it.

pub mod editor;
#[cfg(test)]
mod tests;

use std::time::{SystemTime, UNIX_EPOCH};

use bmc_forge_ui::list::{self, RowForm, RowSize, Trailing};
use bmc_forge_ui::pager::{self, PagerArrow};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, ROW_GAP, SCREEN_MARGIN};
use bmc_forge_ui::state::Toggle;
use bmc_forge_ui::{Availability, ListGroup, ListRow, Pager, PillButton, Theme, TypeRole};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{Color, CrossAlign, Draw, FontWeight, Justify, Node, canvas, col, props, row};
use bmc_system_overlay::{AlarmNextRing, Days, ListedAlarm, RingKind};

use super::SettingsScreen;
use super::clock::{self, HourFormat, Weekday};
use crate::alarm_list::{self, ADD_KEY, PAGE_DOWN_KEY, PAGE_SIZE, PAGE_UP_KEY};
use crate::ui::parts::line;

/// An alarm's row draws its own content over the library's tall row.
const ROW_HEIGHT: f32 = RowSize::Tall.height();
/// The time and the room after it, so the days line up from row to row:
/// the widest time, 23:59 or 12:45 PM, and the same gap after it on either clock.
const TIME_COLUMN_24H: f32 = 140.0;
const TIME_COLUMN_12H: f32 = 190.0;
/// The cell each two-letter day is centred in.
const DAY_WIDTH: f32 = 44.0;
/// Between the next ring and the switch.
const SWITCH_GAP: f32 = 32.0;
const EMPTY_ICON: f32 = 48.0;

/// What the compositor said about the alarms and the clock they are shown on.
#[derive(Debug, Clone, PartialEq)]
pub struct AlarmData {
    /// `None` until the first list arrives.
    pub alarms: Option<Vec<ListedAlarm>>,
    pub clock: HourFormat,
    pub first_day: Weekday,
    /// When the open editor's draft would ring, `None` while bmc has not said.
    pub draft_ring: Option<SystemTime>,
    /// The moment the screen is drawn for, fixed in a gallery card.
    pub now: SystemTime,
}

impl Default for AlarmData {
    fn default() -> Self {
        Self {
            alarms: None,
            clock: HourFormat::H24,
            first_day: Weekday::Monday,
            draft_ring: None,
            now: SystemTime::UNIX_EPOCH,
        }
    }
}

/// The alarm list's own state: which page shows, what is waiting, what failed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlarmListView {
    /// The page shown, counted from 0.
    pub page: usize,
    pub switching: Vec<PendingSwitch>,
    /// The switches bmc refused, while their rows say so.
    pub refused: Vec<RefusedSwitch>,
    /// Whether the list is late enough for skeleton rows.
    pub skeleton: bool,
}

impl AlarmListView {
    /// Whether `alarm`'s switch shows on: as it was turned here, or as bmc listed it.
    #[must_use]
    pub fn shows_on(&self, alarm: &ListedAlarm) -> bool {
        shows_on(&self.switching, alarm)
    }
}

/// Whether `alarm`'s switch shows on, given the switches turned here and not yet settled.
pub(crate) fn shows_on(switching: &[PendingSwitch], alarm: &ListedAlarm) -> bool {
    switching
        .iter()
        .find(|switch| switch.id == alarm.id)
        .map_or(alarm.enabled, |switch| switch.enabled)
}

/// A switch turned here that bmc has not settled yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSwitch {
    /// The alarm's id.
    pub id: String,
    /// The state it was turned to.
    pub enabled: bool,
}

/// A switch bmc would not turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedSwitch {
    pub id: String,
    /// The state it was turned to.
    pub enabled: bool,
    pub failure: Failure,
}

/// Why a change to an alarm did not happen, as the tray words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// bmc could not store the change.
    NotSaved,
    /// bmc could not set the alarm to ring, or take it off.
    NotScheduled,
    /// No answer came before the tray stopped waiting; the change may still land.
    TooLong,
    /// A refusal the tray has no words for.
    Other,
}

/// The header's action, worded for this frame.
pub(super) struct HeaderAction {
    label: String,
    availability: Availability,
}

impl HeaderAction {
    pub(super) fn button<'a>(&'a self, screen: &SettingsScreen<'_>) -> PillButton<'a> {
        PillButton {
            icon: screen.icons.add,
            availability: self.availability,
            ripple: screen.ripple(ADD_KEY),
            ..PillButton::new(&self.label, ADD_KEY)
        }
    }
}

/// The page under the header.
pub(super) fn page(screen: &SettingsScreen<'_>, width: f32) -> Node {
    match screen.alarms.alarms.as_deref() {
        None if screen.alarm_list.skeleton => skeleton(screen.theme, width),
        None => col(props!(width: width), []),
        Some([]) => empty(screen, width),
        Some(alarms) => list(screen, alarms, width),
    }
}

/// "Add alarm" beside the title: disabled until the list arrives, and hidden while it is empty,
/// where the page has its own.
pub(super) fn header_action(screen: &SettingsScreen<'_>) -> Option<HeaderAction> {
    match screen.alarms.alarms.as_deref() {
        Some([]) => None,
        Some(_) => Some(HeaderAction {
            label: add_alarm(screen.intl),
            availability: Availability::Enabled,
        }),
        None => Some(HeaderAction {
            label: if screen.alarm_list.skeleton {
                format_message!(
                    screen.intl,
                    default_message: "Loading alarms…",
                    description: "Settings › Alarms, the disabled Add alarm button beside the title while the alarm list has not arrived",
                )
            } else {
                add_alarm(screen.intl)
            },
            availability: Availability::Disabled,
        }),
    }
}

/// The line under Alarms in the category column: when the next alarm rings.
pub(super) fn summary(screen: &SettingsScreen<'_>) -> Option<String> {
    summary_of(screen.intl, screen.alarms, screen.alarm_list)
}

/// When the next alarm rings, or that none will: under Alarms in Settings and on the main page's tile.
/// `None` while the list or the next ring is not known yet.
#[must_use]
pub fn summary_of(intl: &Intl, data: &AlarmData, list: &AlarmListView) -> Option<String> {
    let alarms = data.alarms.as_deref()?;
    if alarms.is_empty() {
        return Some(format_message!(
            intl,
            default_message: "No alarms",
            description: "Settings tray, under Alarms in Settings and on the main page's Alarms tile when the Deck has no alarms",
        ));
    }
    let mut on = alarms
        .iter()
        .filter(|alarm| list.shows_on(alarm))
        .peekable();
    if on.peek().is_none() {
        return Some(format_message!(
            intl,
            default_message: "All alarms off",
            description: "Settings tray, under Alarms in Settings and on the main page's Alarms tile when every alarm is turned off",
        ));
    }
    // An alarm turned on here has no ring until bmc lists it again, so the next of the others stands in.
    let (ring, alarm) = on
        .filter_map(|alarm| Some((alarm.next_ring?, alarm)))
        .min_by_key(|(ring, _)| ring.utc)?;
    if ring.kind == RingKind::Snoozed {
        return next_ring(intl, ring, data.now);
    }
    let day = Weekday::from_wire(ring.weekday)?;
    let time = clock::time_label(intl, alarm.hour, alarm.minute, data.clock);
    Some(clock::next_ring_label(intl, day, &time))
}

fn add_alarm(intl: &Intl) -> String {
    format_message!(
        intl,
        default_message: "Add alarm",
        description: "Settings › Alarms, the button that opens the editor for a new alarm",
    )
}

/// The room under the header: the screen less its top and bottom margins,
/// the header and the gap under it, both a margin as `SettingsScreen::view` lays them out.
fn page_height(screen: &SettingsScreen<'_>) -> f32 {
    let margins = 2.0 * SCREEN_MARGIN;
    let under_header = SCREEN_MARGIN;
    screen.height - margins - bmc_forge_ui::header_bar::HEIGHT - under_header
}

/// A full page of rows, which the pager centres itself on whichever page shows.
#[expect(clippy::cast_precision_loss, reason = "a page holds a handful of rows")]
fn full_page_height() -> f32 {
    PAGE_SIZE as f32 * ROW_HEIGHT + (PAGE_SIZE - 1) as f32 * ROW_GAP
}

fn empty(screen: &SettingsScreen<'_>, width: f32) -> Node {
    let intl = screen.intl;
    let scheme = &screen.theme.scheme;
    let title = format_message!(
        intl,
        default_message: "No alarms",
        description: "Settings › Alarms, the title in the middle of the page when the Deck has no alarms",
    );
    let hint = format_message!(
        intl,
        default_message: "Add one here or in the web app.",
        description: "Settings › Alarms, under No alarms in the middle of the empty page; the Add alarm button follows",
    );
    let label = add_alarm(intl);
    col(
        props!(
            width: width,
            height: page_height(screen),
            cross_align: CrossAlign::Center,
            justify_content: Justify::Center,
        ),
        [
            canvas(
                props!(width: EMPTY_ICON, height: EMPTY_ICON),
                [Draw::svg_id(
                    0.0,
                    0.0,
                    EMPTY_ICON,
                    EMPTY_ICON,
                    screen.icons.alarm,
                    scheme.on_surface_variant,
                )],
            ),
            gap(BLOCK_GAP),
            line(TypeRole::TITLE.style(scheme.on_surface), title),
            gap(GAP_SMALL),
            line(TypeRole::BODY_SMALL.style(scheme.on_surface_variant), hint),
            gap(SCREEN_MARGIN),
            PillButton {
                icon: screen.icons.add,
                emphasis: Emphasis::Filled,
                ripple: screen.ripple(ADD_KEY),
                ..PillButton::new(&label, ADD_KEY)
            }
            .view(screen.theme),
        ],
    )
}

/// One alarm's row as this frame draws it.
struct AlarmRow<'a> {
    alarm: &'a ListedAlarm,
    row_key: String,
    switch_key: String,
    time: String,
    on: bool,
    /// The next ring, right-aligned before the switch, or the refusal in place of the days.
    note: Option<Note>,
}

enum Note {
    NextRing(String),
    Refused(String),
}

fn list(screen: &SettingsScreen<'_>, alarms: &[ListedAlarm], width: f32) -> Node {
    let ordered = alarm_list::in_order(alarms);
    let pages = alarm_list::page_count(ordered.len());
    let page = screen.alarm_list.page.min(pages - 1);
    let rows: Vec<AlarmRow<'_>> = ordered
        .into_iter()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(|alarm| alarm_row(screen, alarm))
        .collect();
    let label = format_message!(
        screen.intl,
        default_message: "{page}/{count}",
        description: "Settings › Alarms, between the alarm list's up and down arrows: the page shown and how many there are, such as 2/3; page and count are whole numbers",
        values: { page: (page + 1).to_string(), count: pages.to_string() },
    );
    let pager = Pager {
        page,
        count: pages,
        label: &label,
        up: PagerArrow {
            icon: screen.icons.chevron_up,
            ripple: screen.ripple(PAGE_UP_KEY),
            key: PAGE_UP_KEY,
        },
        down: PagerArrow {
            icon: screen.icons.chevron_down,
            ripple: screen.ripple(PAGE_DOWN_KEY),
            key: PAGE_DOWN_KEY,
        },
        height: full_page_height(),
    }
    .view(screen.theme);
    match pager {
        Some(pager) => {
            let rows_width = width - pager::WIDTH - BLOCK_GAP;
            row(
                props!(width: width),
                [rows_view(screen, &rows, rows_width), gap(BLOCK_GAP), pager],
            )
        }
        None => rows_view(screen, &rows, width),
    }
}

fn alarm_row<'a>(screen: &SettingsScreen<'_>, alarm: &'a ListedAlarm) -> AlarmRow<'a> {
    let intl = screen.intl;
    let on = screen.alarm_list.shows_on(alarm);
    let refused = screen
        .alarm_list
        .refused
        .iter()
        .find(|refused| refused.id == alarm.id);
    let note = match refused {
        Some(refused) => Some(Note::Refused(refusal_note(intl, refused))),
        None => alarm
            .next_ring
            .filter(|_| on)
            .and_then(|ring| next_ring(intl, ring, screen.alarms.now))
            .map(Note::NextRing),
    };
    AlarmRow {
        alarm,
        row_key: alarm_list::row_key(&alarm.id),
        switch_key: alarm_list::switch_key(&alarm.id),
        time: clock::time_label(intl, alarm.hour, alarm.minute, screen.alarms.clock),
        on,
        note,
    }
}

/// Why a switch flipped back, in its row for a few seconds.
fn refusal_note(intl: &Intl, refused: &RefusedSwitch) -> String {
    match (refused.failure, refused.enabled) {
        (Failure::NotSaved, _) => format_message!(
            intl,
            default_message: "Couldn't save it",
            description: "Settings › Alarms, in an alarm's row for a few seconds after its switch flipped back because the Deck could not store the change",
        ),
        (Failure::NotScheduled, true) => format_message!(
            intl,
            default_message: "Couldn't set it to ring",
            description: "Settings › Alarms, in an alarm's row for a few seconds after turning it on failed because the Deck could not set it to ring",
        ),
        (Failure::NotScheduled, false) => format_message!(
            intl,
            default_message: "Couldn't take it off",
            description: "Settings › Alarms, in an alarm's row for a few seconds after turning it off failed because the Deck could not stop it from ringing",
        ),
        (Failure::TooLong, _) => format_message!(
            intl,
            default_message: "Took too long",
            description: "Settings › Alarms, in an alarm's row for a few seconds after its switch flipped back because the Deck did not answer in time",
        ),
        (Failure::Other, true) => format_message!(
            intl,
            default_message: "Couldn't turn on",
            description: "Settings › Alarms, in an alarm's row for a few seconds after the Deck failed to turn the alarm on",
        ),
        (Failure::Other, false) => format_message!(
            intl,
            default_message: "Couldn't turn off",
            description: "Settings › Alarms, in an alarm's row for a few seconds after the Deck failed to turn the alarm off",
        ),
    }
}

/// "in 9h 30m", or "Snoozed · in 4m" for a snooze, in minutes as the clock reads them;
/// `None` for a ring already past.
fn next_ring(intl: &Intl, ring: AlarmNextRing, now: SystemTime) -> Option<String> {
    let minutes = minutes_until(ring.utc, now)?;
    let duration = clock::duration_label(intl, minutes);
    Some(if ring.kind == RingKind::Snoozed {
        format_message!(
            intl,
            default_message: "Snoozed · in {duration}",
            description: "Settings tray, for a snoozed alarm: in its row in Settings › Alarms, under Alarms in Settings, on the main page's Alarms tile and in the alarm editor's header: how long until the snooze rings; duration is abbreviated such as 4m",
            values: { duration: duration },
        )
    } else {
        format_message!(
            intl,
            default_message: "in {duration}",
            description: "Settings › Alarms, in an alarm's row: how long until it rings next; duration is abbreviated hours and minutes such as 9h 30m",
            values: { duration: duration },
        )
    })
}

/// The minutes from `now` to `utc` as the clock reads them, from the minute it shows now
/// to the one it shows then: the count moves only as the minute turns, when the tray redraws,
/// and a snooze due partway through a minute never reads a minute more than the clock.
/// A moment due within the minute still reads as a minute away, never "in 0m".
/// `None` for a moment already past.
fn minutes_until(utc: SystemTime, now: SystemTime) -> Option<u64> {
    utc.duration_since(now).ok()?;
    let minute_of = |moment: SystemTime| {
        moment
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs().div_euclid(60))
    };
    Some((minute_of(utc) - minute_of(now)).max(1))
}

/// The library's grouped rows draw the bodies, the presses and the switches;
/// each row's time, days and note are laid over them.
fn rows_view(screen: &SettingsScreen<'_>, rows: &[AlarmRow<'_>], width: f32) -> Node {
    let group = ListGroup {
        rows: rows
            .iter()
            .map(|alarm_row| ListRow {
                icon: None,
                title: "",
                supporting: None,
                size: RowSize::Tall,
                trailing: Trailing::Switch {
                    state: Toggle::from(alarm_row.on),
                    key: &alarm_row.switch_key,
                },
                availability: Availability::Enabled,
                ripple: screen.ripple(&alarm_row.row_key),
                key: &alarm_row.row_key,
                form: RowForm::Content,
            })
            .collect(),
        width,
    }
    .view(screen.theme);
    let words_width = width - list::PADDING - bmc_forge_ui::switch::WIDTH - SWITCH_GAP;
    let words = col(
        props!(inset_top: 0.0, inset_left: 0.0, width: words_width, gap: ROW_GAP),
        rows.iter()
            .map(|alarm_row| row_words(screen, alarm_row, words_width)),
    );
    col(props!(width: width), [group, words])
}

fn row_words(screen: &SettingsScreen<'_>, alarm_row: &AlarmRow<'_>, width: f32) -> Node {
    let scheme = &screen.theme.scheme;
    // An alarm that is off keeps its row but steps back.
    let dim = |color| {
        if alarm_row.on {
            color
        } else {
            Availability::Disabled.paint(scheme, color)
        }
    };
    let time_column = match screen.alarms.clock {
        HourFormat::H24 => TIME_COLUMN_24H,
        HourFormat::H12 => TIME_COLUMN_12H,
    };
    let mut children = vec![
        gap(list::PADDING),
        col(
            props!(width: time_column),
            [line(
                TypeRole::DISPLAY.style(dim(scheme.on_surface)),
                alarm_row.time.clone(),
            )],
        ),
        // A refusal shows for a few seconds on the row the user just flipped,
        // so it takes the days' room rather than squeezing them.
        match &alarm_row.note {
            Some(Note::Refused(text)) => {
                let mut style = TypeRole::BODY_SMALL.style(scheme.on_surface);
                style.weight = FontWeight::BOLD;
                line(style, text.clone())
            }
            Some(Note::NextRing(_)) | None => days(screen, alarm_row.alarm.days, &dim),
        },
        col(props!(flex: 1), []),
    ];
    if let Some(Note::NextRing(text)) = &alarm_row.note {
        children.push(line(
            TypeRole::BODY_SMALL.style(scheme.on_surface_variant),
            text.clone(),
        ));
    }
    row(
        props!(width: width, height: ROW_HEIGHT, cross_align: CrossAlign::Center),
        children,
    )
}

/// The week from its first day, the alarm's days lit, or "Once" for an alarm with none.
fn days(screen: &SettingsScreen<'_>, days: Days, dim: &dyn Fn(Color) -> Color) -> Node {
    let intl = screen.intl;
    let scheme = &screen.theme.scheme;
    if days.is_empty() {
        let once = format_message!(
            intl,
            default_message: "Once",
            description: "Settings › Alarms, in an alarm's row in place of the weekdays: the alarm rings only once",
        );
        return line(
            TypeRole::BODY_SMALL.style(dim(scheme.on_surface_variant)),
            once,
        );
    }
    row(
        props!(),
        Weekday::week_from(screen.alarms.first_day).map(|day| {
            let style = if days.contains(day.day()) {
                let mut lit = TypeRole::BODY_SMALL.style(dim(scheme.on_surface));
                lit.weight = FontWeight::BOLD;
                lit
            } else {
                TypeRole::BODY_SMALL.style(dim(scheme.outline))
            };
            col(
                props!(width: DAY_WIDTH, cross_align: CrossAlign::Center),
                [line(style, clock::weekday_label(intl, day))],
            )
        }),
    )
}

/// A page of the list's rows with bars for their words, while the list is late.
fn skeleton(theme: &Theme, width: f32) -> Node {
    let placeholder = || ListRow {
        icon: None,
        title: "",
        supporting: None,
        size: RowSize::Tall,
        trailing: Trailing::Switch {
            state: Toggle::Off,
            key: "",
        },
        availability: Availability::Disabled,
        ripple: None,
        key: "",
        form: RowForm::Skeleton,
    };
    ListGroup {
        rows: (0..PAGE_SIZE).map(|_| placeholder()).collect(),
        width,
    }
    .view(theme)
}

/// Empty space `size` along a row or down a column.
fn gap(size: f32) -> Node {
    col(props!(width: size, height: size), [])
}
