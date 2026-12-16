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

//! The System section of the right sidebar,
//! the counterpart of [`crate::params_ui`]'s Params section.
//!
//! Its controls edit a copy of the snapshot.
//!
//! A changed snapshot, its language included,
//! reaches every tile through [`TestbedApp::apply_system_update`].
//!
//! It records a `SystemDelivery` and, with auto-capture on, a debounced `Capture`,
//! so each settled state yields one frame, as the Params section does.

use bmc_intl::Language;
use bmc_wasm_protocol::system::{
    DateFormat, DateLayout, NumberFormat, NumberStyle, TemperatureUnit, TimeFormat, UnitSystem,
    Weekday,
};
use bmc_wasm_runtime::fixture_languages::FIXTURE_LANGUAGES;
use bmc_wasm_runtime::unified_fixture::UnifiedEvent;
use bmc_wasm_runtime::{NextAlarm, SystemSnapshot};

use super::TestbedApp;
use super::ui_helpers::{combo_cell, key_label};
use super::view::{Delivery, ViewCommand};

impl TestbedApp {
    /// Push a new system snapshot to every tile's runtime via `deliver_system_update`,
    /// update the local cache, and (when recording is active) append a `SystemDelivery`
    /// event to the timeline plus a debounced auto-`Capture`.
    ///
    /// See [`super::recording::record_delivery`] for the debounce semantics.
    /// A no-op when the new snapshot matches the cached one.
    pub(super) fn apply_system_update(&mut self, new_system: SystemSnapshot) {
        if new_system != self.state().system {
            self.deliver_system(new_system);
        }
    }

    fn deliver_system(&mut self, new_system: SystemSnapshot) {
        for view in self.stage.tiles_mut() {
            view.send(ViewCommand::Deliver(Delivery::System(Box::new(
                new_system.clone(),
            ))));
        }
        self.recording_mode
            .record_delivery(|| UnifiedEvent::SystemDelivery {
                system: new_system.clone(),
            });
        self.state_mut().system = new_system;
    }

    /// Render the system-mutation form directly into the provided UI.
    ///
    /// Called from [`Self::paint_right_panel`] underneath the Params grid;
    /// shares the right sidebar's `ScrollArea` rather than owning its own
    /// `SidePanel`. The system channel is host-defined and applies to every
    /// widget, so this section is always shown — there's no manifest-empty
    /// short-circuit.
    ///
    /// Controls map to the `SystemSnapshot` fields, plus a toggle
    /// that switches `next_alarm` between `None` and `Some { … }`.
    ///
    /// Returns `true` when any control mutated `working`.
    pub(super) fn paint_system_section(
        scroll: &mut egui::Ui,
        working: &mut SystemSnapshot,
    ) -> bool {
        let mut changed = false;
        egui::Grid::new("system_grid")
            .num_columns(2)
            .spacing([12.0, ROW_GAP])
            .min_col_width(0.0)
            .show(scroll, |grid| {
                changed |= paint_enum_row(
                    grid,
                    "language",
                    &mut working.settings.language,
                    &FIXTURE_LANGUAGES.offered,
                    Language::tag,
                );
                changed |= paint_timezone_row(grid, &mut working.settings.timezone);
                changed |= paint_enum_row(
                    grid,
                    "time_format",
                    &mut working.settings.time_format,
                    TIME_FORMAT_VARIANTS,
                    time_format_label,
                );
                changed |= paint_enum_row(
                    grid,
                    "date_format",
                    &mut working.settings.date_format,
                    DATE_LAYOUT_CHOICES,
                    date_layout_label,
                );
                changed |= paint_enum_row(
                    grid,
                    "number_format",
                    &mut working.settings.number_format,
                    NUMBER_STYLE_CHOICES,
                    number_style_label,
                );
                changed |= paint_enum_row(
                    grid,
                    "first_day_of_week",
                    &mut working.settings.first_day_of_week,
                    WEEKDAY_VARIANTS,
                    weekday_label,
                );
                changed |= paint_enum_row(
                    grid,
                    "temperature_unit",
                    &mut working.settings.temperature_unit,
                    TEMPERATURE_UNIT_VARIANTS,
                    temperature_unit_label,
                );
                changed |= paint_enum_row(
                    grid,
                    "unit_system",
                    &mut working.settings.unit_system,
                    UNIT_SYSTEM_VARIANTS,
                    unit_system_label,
                );
                changed |= paint_next_alarm_rows(grid, &mut working.next_alarm);
                changed |= paint_night_mode_row(grid, &mut working.night_mode);
            });
        changed
    }
}

/// Air between sidebar rows, enough that a checkbox row still reads as one.
pub(super) const ROW_GAP: f32 = 8.0;

/// One grid row.
///
/// ```text
/// key         [ control fills cell_w        ]
/// ─label_resp─^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
/// ```
///
/// `control` receives the cell `Ui`, its width, and the label's `Response` —
/// so it can wire label-click to focus / toggle the adjacent widget.
///
/// Every row stands at [`row_height`] with key and control centred in it,
/// so fields, selects and checkboxes read as one column of equal blocks.
pub(super) fn row<R>(
    grid: &mut egui::Ui,
    key: &str,
    control: impl FnOnce(&mut egui::Ui, f32, &egui::Response) -> R,
) -> R {
    let row_h = row_height(grid);
    let label_resp = grid
        .with_layout(egui::Layout::left_to_right(egui::Align::Center), |cell| {
            cell.set_min_height(row_h);
            cell.add(key_label(key))
        })
        .inner;
    let cell_w = grid.available_width();
    let r = grid
        .allocate_ui_with_layout(
            egui::vec2(cell_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |slot| control(slot, cell_w, &label_resp),
        )
        .inner;
    grid.end_row();
    r
}

/// The height every sidebar control occupies — a select's, the tallest.
pub(super) fn row_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Body) + 2.0 * ui.spacing().button_padding.y
}

/// Text margin that lands a field on [`row_height`]: `TextEdit` sizes from
/// its own margin and ignores `interact_size`.
pub(super) fn field_margin(ui: &egui::Ui) -> egui::Margin {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "button padding is a few pixels"
    )]
    egui::Margin::symmetric(4, ui.spacing().button_padding.y as i8)
}

fn supported_tz_names() -> impl Iterator<Item = &'static str> {
    bmc_shared_time::time::Timezone::list()
        .iter()
        .map(bmc_shared_time::time::Timezone::iana)
}

/// Searchable IANA timezone picker over [`supported_tz_names`].
fn paint_timezone_row(grid: &mut egui::Ui, value: &mut String) -> bool {
    row(grid, "timezone", |slot, _w, label| {
        let margin = field_margin(slot);
        let resp = slot.add(
            egui_autocomplete::AutoCompleteTextEdit::new(value, supported_tz_names())
                .max_suggestions(20)
                .highlight_matches(true)
                .popup_on_focus(true)
                .set_text_edit_properties(move |text_edit| text_edit.margin(margin)),
        );
        if label.clicked() {
            resp.request_focus();
        }
        resp.changed()
    })
}

fn paint_enum_row<T: Copy + PartialEq, L: Into<egui::WidgetText>>(
    grid: &mut egui::Ui,
    key: &str,
    value: &mut T,
    variants: &[T],
    label: fn(T) -> L,
) -> bool {
    row(grid, key, |slot, w, _label| {
        combo_cell(slot, key, w, label(*value), |menu| {
            let mut changed = false;
            for &variant in variants {
                let option = menu.selectable_label(*value == variant, label(variant));
                if super::ui_helpers::with_pointer(option).clicked() {
                    *value = variant;
                    changed = true;
                }
            }
            changed
        })
    })
}

/// ```text
/// next_alarm   [x]          ← toggle row
/// name         [ Wake up ]  ← shown only when toggled on
/// fire_at_ms   [ 1747… ]
/// ```
fn paint_next_alarm_rows(grid: &mut egui::Ui, next_alarm: &mut Option<NextAlarm>) -> bool {
    let mut changed = row(grid, "next_alarm", |slot, _w, label| {
        let mut scheduled = next_alarm.is_some();
        let cb_changed = slot.checkbox(&mut scheduled, "").changed();
        let label_clicked = label.clicked();
        if label_clicked {
            scheduled = !scheduled;
        }
        if cb_changed || label_clicked {
            *next_alarm = scheduled.then(|| NextAlarm {
                // Default fire time: roughly +1h from now.
                // The operator edits it via the rows below once the toggle flips on.
                fire_at_utc_ms: chrono::Utc::now().timestamp_millis() + 3_600_000,
                name: "Wake up".to_owned(),
            });
            true
        } else {
            false
        }
    });

    if let Some(alarm) = next_alarm.as_mut() {
        changed |= row(grid, "name", |slot, _w, label| {
            let margin = field_margin(slot);
            let resp = slot.add(
                egui::TextEdit::singleline(&mut alarm.name)
                    .desired_width(f32::INFINITY)
                    .margin(margin),
            );
            if label.clicked() {
                resp.request_focus();
            }
            resp.changed()
        });
        changed |= row(grid, "fire_at_utc_ms", |slot, _w, label| {
            let resp = slot.add(egui::DragValue::new(&mut alarm.fire_at_utc_ms).speed(60_000.0));
            if label.clicked() {
                resp.request_focus();
            }
            resp.changed()
        });
    }
    changed
}

fn paint_night_mode_row(grid: &mut egui::Ui, active: &mut bool) -> bool {
    row(grid, "night_mode", |slot, _w, label| {
        let cb_changed = slot.checkbox(active, "").changed();
        let label_clicked = label.clicked();
        if label_clicked {
            *active = !*active;
        }
        cb_changed || label_clicked
    })
}

// ── Enum variant tables + labels ────────────────────────────────────

const TIME_FORMAT_VARIANTS: &[TimeFormat] = &[TimeFormat::Hour12, TimeFormat::Hour24];

fn time_format_label(t: TimeFormat) -> &'static str {
    match t {
        TimeFormat::Hour12 => "Hour12",
        TimeFormat::Hour24 => "Hour24",
    }
}

const DATE_LAYOUT_CHOICES: &[DateLayout] = &[
    DateLayout::FollowLanguage,
    DateLayout::Fixed(DateFormat::DdMmYyyyDot),
    DateLayout::Fixed(DateFormat::DdMmYyyySlash),
    DateLayout::Fixed(DateFormat::DMYyyySlash),
    DateLayout::Fixed(DateFormat::MDYyyySlash),
    DateLayout::Fixed(DateFormat::DdMmYyyyDash),
    DateLayout::Fixed(DateFormat::YyyyMDSlash),
    DateLayout::Fixed(DateFormat::YyyyMmDdDot),
    DateLayout::Fixed(DateFormat::YyyyMmDdDash),
];

fn date_layout_label(choice: DateLayout) -> &'static str {
    match choice {
        DateLayout::FollowLanguage => "Follow the language",
        DateLayout::Fixed(DateFormat::DdMmYyyyDot) => "DD.MM.YYYY",
        DateLayout::Fixed(DateFormat::DdMmYyyySlash) => "DD/MM/YYYY",
        DateLayout::Fixed(DateFormat::DMYyyySlash) => "D/M/YYYY",
        DateLayout::Fixed(DateFormat::MDYyyySlash) => "M/D/YYYY",
        DateLayout::Fixed(DateFormat::DdMmYyyyDash) => "DD-MM-YYYY",
        DateLayout::Fixed(DateFormat::YyyyMDSlash) => "YYYY/M/D",
        DateLayout::Fixed(DateFormat::YyyyMmDdDot) => "YYYY.MM.DD",
        DateLayout::Fixed(DateFormat::YyyyMmDdDash) => "YYYY-MM-DD",
    }
}

const NUMBER_STYLE_CHOICES: &[NumberStyle] = &[
    NumberStyle::FollowLanguage,
    NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
    NumberStyle::Fixed(NumberFormat::CommaGroupDotDecimal),
    NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal),
    NumberStyle::Fixed(NumberFormat::SpaceGroupDotDecimal),
];

fn number_style_label(choice: NumberStyle) -> &'static str {
    match choice {
        NumberStyle::FollowLanguage => "Follow the language",
        NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal) => "1 234 567,89",
        NumberStyle::Fixed(NumberFormat::CommaGroupDotDecimal) => "1,234,567.89",
        NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal) => "1.234.567,89",
        NumberStyle::Fixed(NumberFormat::SpaceGroupDotDecimal) => "1 234 567.89",
    }
}

const WEEKDAY_VARIANTS: &[Weekday] = &[
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
    Weekday::Saturday,
    Weekday::Sunday,
];

fn weekday_label(w: Weekday) -> &'static str {
    match w {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    }
}

const TEMPERATURE_UNIT_VARIANTS: &[TemperatureUnit] =
    &[TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit];

fn temperature_unit_label(u: TemperatureUnit) -> &'static str {
    match u {
        TemperatureUnit::Celsius => "Celsius",
        TemperatureUnit::Fahrenheit => "Fahrenheit",
    }
}

const UNIT_SYSTEM_VARIANTS: &[UnitSystem] = &[UnitSystem::Metric, UnitSystem::Imperial];

fn unit_system_label(u: UnitSystem) -> &'static str {
    match u {
        UnitSystem::Metric => "Metric",
        UnitSystem::Imperial => "Imperial",
    }
}

#[cfg(test)]
mod tests {
    use super::supported_tz_names;
    use bmc_shared_time::time::Timezone;
    use std::str::FromStr;

    #[test]
    fn dropdown_names_all_resolve_via_host_validator() {
        let mut unresolved: Vec<&str> = supported_tz_names()
            .filter(|name| Timezone::from_str(name).is_err())
            .collect();
        unresolved.sort_unstable();
        assert!(
            unresolved.is_empty(),
            "testbed offers {} tz name(s) the host validator rejects: {:?}",
            unresolved.len(),
            unresolved,
        );
    }
}
