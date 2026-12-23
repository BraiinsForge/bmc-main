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

//! What the scene editor remembers between frames: a draft of the scene,
//! which Add or Save sends to bmc whole and ✕ drops.

pub(crate) mod grid;

use std::time::{Duration, Instant};

use bmc_system_overlay::{
    InstalledWidget, ListedScene, ListedWidget, SavedWidget, SceneManagementRequest, SceneOutcome,
    SceneResult, SlotGrid, WidgetSize,
};

use self::grid::{Cell, Direction, Layout, Spot, Step};
use crate::alarms::REQUEST_TIMEOUT;
use crate::ui::settings::scenes::editor::{EditorRefusal, SceneEditorView};

/// Every editor key starts so.
pub const KEY_PREFIX: &str = "scene_editor_";
/// ✕, which leaves without saving.
pub const CLOSE_KEY: &str = "scene_editor_close";
/// Add on a new scene, Save on one that exists.
pub const SAVE_KEY: &str = "scene_editor_save";
pub const DELETE_KEY: &str = "scene_editor_delete";
pub const DELETE_CONFIRM_KEY: &str = "scene_editor_delete_confirm";
pub const DELETE_CANCEL_KEY: &str = "scene_editor_delete_cancel";
pub const PICKER_CANCEL_KEY: &str = "scene_editor_picker_cancel";
pub const PICKER_UP_KEY: &str = "scene_editor_picker_up";
pub const PICKER_DOWN_KEY: &str = "scene_editor_picker_down";
/// The stage between its widgets and free slots, where a tap puts the tapped widget away.
pub const STAGE_KEY: &str = "scene_editor_stage";
pub const REMOVE_KEY: &str = "scene_editor_selected_remove";
const CELL_PREFIX: &str = "scene_editor_cell:";
const BLOCK_PREFIX: &str = "scene_editor_block:";
const PICK_PREFIX: &str = "scene_editor_pick:";
/// Names a widget the draft added, which bmc has no id for yet.
const NEW_WIDGET_PREFIX: &str = "new:";
pub const PICKER_COLUMNS: usize = 3;
pub const PICKER_ROWS: usize = 3;
pub const PICKER_PAGE_SIZE: usize = PICKER_ROWS * PICKER_COLUMNS;
const REFUSAL_SHOWS_FOR: Duration = Duration::from_secs(4);
/// Two blinks of what stood in the way.
const BLINKS_FOR: Duration = Duration::from_millis(800);

#[must_use]
pub fn cell_key(row: u8, col: u8) -> String {
    format!("{CELL_PREFIX}{row}:{col}")
}

#[must_use]
pub fn block_key(id: &str) -> String {
    format!("{BLOCK_PREFIX}{id}")
}

#[must_use]
pub fn pick_key(id: &str) -> String {
    format!("{PICK_PREFIX}{id}")
}

/// Resizes the selected widget to `size`.
#[must_use]
pub fn resize_key(size: WidgetSize) -> &'static str {
    match size {
        WidgetSize::Small => "scene_editor_selected_small",
        WidgetSize::Medium => "scene_editor_selected_medium",
        WidgetSize::Large => "scene_editor_selected_large",
        WidgetSize::Full => "scene_editor_selected_full",
    }
}

/// Moves the selected widget a slot `direction`.
#[must_use]
pub fn move_key(direction: Direction) -> &'static str {
    match direction {
        Direction::Up => "scene_editor_move_up",
        Direction::Left => "scene_editor_move_left",
        Direction::Right => "scene_editor_move_right",
        Direction::Down => "scene_editor_move_down",
    }
}

/// Whether bmc would refuse the draft another widget: the scene is on, or not made yet,
/// and its widgets past the ones running already take the room the Deck has left.
#[must_use]
pub fn at_capacity(editor: &SceneEditorView, widget_room: Option<usize>) -> bool {
    editor
        .running
        .zip(widget_room)
        .is_some_and(|(running, room)| editor.widgets.len() >= running + room)
}

/// The picker's pages; with nothing to offer, one still says so.
#[must_use]
pub fn picker_pages(offered: usize) -> usize {
    offered.div_ceil(PICKER_PAGE_SIZE).max(1)
}

fn parse_cell(key: &str) -> Option<Cell> {
    let (row, col) = key.strip_prefix(CELL_PREFIX)?.split_once(':')?;
    Some(Cell {
        row: row.parse().ok()?,
        col: col.parse().ok()?,
    })
}

/// What the request bmc has not answered yet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    Save,
    Delete,
}

#[derive(Debug, Clone, Copy)]
struct Out {
    serial: u32,
    edit: Edit,
    since: Instant,
}

#[derive(Debug, Clone)]
pub(crate) struct SceneEditor {
    view: SceneEditorView,
    out: Option<Out>,
    /// The refusal in the bar, and when it goes.
    refused: Option<(EditorRefusal, Instant)>,
    /// What a refused move ran into, and when it stops blinking.
    blink: Option<(Vec<String>, Instant)>,
    /// Numbers the widgets the draft adds.
    added: usize,
}

/// What a tap in the editor did.
#[derive(Debug, PartialEq)]
pub(crate) enum EditorTap {
    Stay(Option<SceneManagementRequest>),
    /// Back to the list, with the scene to point out, if any.
    Leave(Option<String>),
}

/// How an answer from bmc left the editor.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EditorAnswer {
    Stay,
    /// Saved: back to the list, pointing out the scene saved.
    Saved(String),
    /// The scene is gone, deleted here or elsewhere.
    Gone,
}

impl SceneEditor {
    /// A new scene on `grid`, which runs its widgets once added.
    pub(crate) fn new_scene(grid: SlotGrid) -> Self {
        Self::with(None, 0, grid, Vec::new(), Some(0))
    }

    pub(crate) fn existing(scene: &ListedScene, grid: SlotGrid) -> Self {
        let running = scene.enabled.then_some(scene.widgets.len());
        Self::with(
            Some(scene.id.clone()),
            scene.revision,
            grid,
            scene.widgets.clone(),
            running,
        )
    }

    fn with(
        scene: Option<String>,
        revision: u32,
        grid: SlotGrid,
        widgets: Vec<ListedWidget>,
        running: Option<usize>,
    ) -> Self {
        Self {
            view: SceneEditorView {
                scene,
                revision,
                grid,
                widgets,
                running,
                picker: None,
                picker_page: 0,
                selected: None,
                confirm_delete: false,
                saving: false,
                refusal: None,
                blinking: Vec::new(),
            },
            out: None,
            refused: None,
            blink: None,
            added: 0,
        }
    }

    pub(crate) fn view(&self) -> SceneEditorView {
        SceneEditorView {
            saving: self.out.is_some_and(|out| out.edit == Edit::Save),
            refusal: self.refused.map(|(refusal, _)| refusal),
            blinking: self
                .blink
                .as_ref()
                .map(|(ids, _)| ids.clone())
                .unwrap_or_default(),
            ..self.view.clone()
        }
    }

    /// A complete list from bmc. `false` once the scene edited is gone, which ends the editor.
    pub(crate) fn on_list(&self, scenes: &[ListedScene]) -> bool {
        self.view
            .scene
            .as_deref()
            .is_none_or(|id| scenes.iter().any(|scene| scene.id == id))
    }

    /// bmc's answer to one of the editor's requests, with `scenes` the list it sent ahead of it.
    pub(crate) fn on_result(
        &mut self,
        result: &SceneResult,
        scenes: &[ListedScene],
        now: Instant,
    ) -> EditorAnswer {
        let Some(out) = self.out.filter(|out| out.serial == result.serial) else {
            return EditorAnswer::Stay;
        };
        self.out = None;
        let refusal = match (result.outcome, out.edit) {
            (SceneOutcome::Ok, Edit::Save) => {
                return match result.scene.clone().or_else(|| self.view.scene.clone()) {
                    Some(id) => EditorAnswer::Saved(id),
                    None => EditorAnswer::Gone,
                };
            }
            (SceneOutcome::Ok | SceneOutcome::NotFound, Edit::Delete) => return EditorAnswer::Gone,
            (SceneOutcome::NotFound | SceneOutcome::Failed, _) => EditorRefusal::Failed,
            (SceneOutcome::Busy, _) => EditorRefusal::Busy,
            (SceneOutcome::Unavailable, _) => EditorRefusal::Unavailable,
            (SceneOutcome::Invalid, _) => EditorRefusal::Invalid,
            (SceneOutcome::CapacityFull, _) => EditorRefusal::CapacityFull,
            (SceneOutcome::Conflict, _) => {
                self.start_over_from(scenes);
                EditorRefusal::Conflict
            }
        };
        self.view.confirm_delete = false;
        self.refuse(refusal, now);
        EditorAnswer::Stay
    }

    /// Drops the draft for the scene as `scenes` lists it now.
    fn start_over_from(&mut self, scenes: &[ListedScene]) {
        let Some(scene) = self
            .view
            .scene
            .as_deref()
            .and_then(|id| scenes.iter().find(|scene| scene.id == id))
        else {
            return;
        };
        *self = Self {
            refused: self.refused,
            added: self.added,
            ..Self::existing(scene, self.view.grid)
        };
    }

    /// What a tap on `key` does, with `installed` and `widget_room` as bmc last sent them;
    /// a request goes out under `serial`.
    pub(crate) fn tap(
        &mut self,
        key: &str,
        installed: &[InstalledWidget],
        widget_room: Option<usize>,
        serial: u32,
        now: Instant,
    ) -> EditorTap {
        // Nothing changes under a request bmc has not answered.
        if self.out.is_some() {
            return EditorTap::Stay(None);
        }
        if key == CLOSE_KEY {
            return EditorTap::Leave(None);
        }
        let full = at_capacity(&self.view, widget_room);
        let tapped = if self.view.confirm_delete {
            self.tap_question(key, serial)
        } else if self.view.picker.is_some() {
            self.tap_picker(key, installed);
            EditorTap::Stay(None)
        } else if key == SAVE_KEY {
            EditorTap::Stay(Some(self.save(serial)))
        } else if self.view.selected.is_some() {
            self.tap_selected(key, full, now);
            EditorTap::Stay(None)
        } else {
            self.tap_stage(key, full, now)
        };
        if let EditorTap::Stay(Some(request)) = &tapped {
            let edit = if matches!(request, SceneManagementRequest::Delete { .. }) {
                Edit::Delete
            } else {
                Edit::Save
            };
            self.out = Some(Out {
                serial,
                edit,
                since: now,
            });
            self.refused = None;
            self.blink = None;
        }
        tapped
    }

    /// The draft as bmc saves it: the widgets it added carry no id.
    fn save(&self, serial: u32) -> SceneManagementRequest {
        SceneManagementRequest::Save {
            serial,
            id: self.view.scene.clone(),
            revision: self.view.revision,
            widgets: self
                .view
                .widgets
                .iter()
                .map(|widget| SavedWidget {
                    id: (!widget.id.starts_with(NEW_WIDGET_PREFIX)).then(|| widget.id.clone()),
                    widget_type: widget.widget_type.clone(),
                    size: widget.size,
                    row: widget.row,
                    col: widget.col,
                })
                .collect(),
        }
    }

    fn tap_question(&mut self, key: &str, serial: u32) -> EditorTap {
        match key {
            DELETE_CANCEL_KEY => self.view.confirm_delete = false,
            DELETE_CONFIRM_KEY => {
                if let Some(id) = self.view.scene.clone() {
                    return EditorTap::Stay(Some(SceneManagementRequest::Delete { serial, id }));
                }
            }
            _ => {}
        }
        EditorTap::Stay(None)
    }

    /// Shows `refusal` in the bar for a while.
    fn refuse(&mut self, refusal: EditorRefusal, now: Instant) {
        self.refused = Some((refusal, now + REFUSAL_SHOWS_FOR));
    }

    /// `full`: the Deck runs as many widgets as it can, so a free slot opens no picker.
    fn tap_stage(&mut self, key: &str, full: bool, now: Instant) -> EditorTap {
        let new = self.view.scene.is_none();
        match key {
            // A new scene has nothing saved to ask about.
            DELETE_KEY if new => return EditorTap::Leave(None),
            DELETE_KEY => self.view.confirm_delete = true,
            key => {
                if let Some(cell) = parse_cell(key) {
                    if !self.layout().free_cells().contains(&cell) {
                        return EditorTap::Stay(None);
                    }
                    if full {
                        self.refuse(EditorRefusal::CapacityFull, now);
                    } else {
                        self.view.picker = Some(cell);
                        self.view.picker_page = 0;
                    }
                } else if let Some(id) = key.strip_prefix(BLOCK_PREFIX) {
                    self.view.selected = Some(id.to_owned());
                }
            }
        }
        EditorTap::Stay(None)
    }

    fn tap_picker(&mut self, key: &str, installed: &[InstalledWidget]) {
        let Some(cell) = self.view.picker else {
            return;
        };
        let choices = self.layout().choices(installed, cell);
        match key {
            PICKER_CANCEL_KEY => self.view.picker = None,
            PICKER_UP_KEY => self.view.picker_page = self.view.picker_page.saturating_sub(1),
            PICKER_DOWN_KEY => {
                let pages = picker_pages(choices.len());
                self.view.picker_page = (self.view.picker_page + 1).min(pages - 1);
            }
            key => {
                let Some((widget, Some(spot))) = key.strip_prefix(PICK_PREFIX).and_then(|id| {
                    choices
                        .iter()
                        .find(|(widget, _)| widget.id == id)
                        .map(|&(widget, spot)| (widget, spot))
                }) else {
                    return;
                };
                self.added += 1;
                let id = format!("{NEW_WIDGET_PREFIX}{}", self.added);
                let picked = ListedWidget {
                    id: id.clone(),
                    widget_type: widget.id.clone(),
                    name: widget.name.clone(),
                    size: spot.size,
                    row: spot.row,
                    col: spot.col,
                };
                self.view.picker = None;
                self.view.widgets.push(picked);
                self.view.selected = Some(id);
            }
        }
    }

    fn tap_selected(&mut self, key: &str, full: bool, now: Instant) {
        let Some(id) = self.view.selected.clone() else {
            return;
        };
        let Some(index) = self.view.widgets.iter().position(|widget| widget.id == id) else {
            self.view.selected = None;
            return;
        };
        let widget = &self.view.widgets[index];
        let step = match key {
            REMOVE_KEY => {
                self.view.widgets.remove(index);
                self.view.selected = None;
                return;
            }
            STAGE_KEY => {
                self.view.selected = None;
                return;
            }
            key if key == block_key(&id) => {
                self.view.selected = None;
                return;
            }
            key if key.starts_with(BLOCK_PREFIX) || parse_cell(key).is_some() => {
                self.view.selected = None;
                self.tap_stage(key, full, now);
                return;
            }
            key => {
                if let Some(direction) = Direction::ALL
                    .into_iter()
                    .find(|&direction| move_key(direction) == key)
                {
                    self.layout().move_step(widget, direction)
                } else if let Some(size) = WidgetSize::ALL
                    .into_iter()
                    .find(|&size| resize_key(size) == key)
                    .filter(|&size| size != widget.size)
                {
                    self.layout().resize(widget, size)
                } else {
                    return;
                }
            }
        };
        match step {
            Step::To(Spot { size, row, col }) => {
                let widget = &mut self.view.widgets[index];
                (widget.size, widget.row, widget.col) = (size, row, col);
            }
            Step::Blocked(in_the_way) => self.blink = Some((in_the_way, now + BLINKS_FOR)),
        }
    }

    fn layout(&self) -> Layout<'_> {
        Layout {
            grid: self.view.grid,
            widgets: &self.view.widgets,
        }
    }

    /// Moves on to `now`: drops a refusal or a blink whose time is up,
    /// and lets go of a request bmc never answered.
    pub(crate) fn tick(&mut self, now: Instant) {
        if self.refused.is_some_and(|(_, until)| until <= now) {
            self.refused = None;
        }
        if self.blink.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.blink = None;
        }
        if self
            .out
            .is_some_and(|out| out.since + REQUEST_TIMEOUT <= now)
        {
            tracing::warn!("no answer to a scene edit; editing again");
            self.out = None;
            self.refuse(EditorRefusal::Failed, now);
        }
    }

    pub(crate) fn next_wake(&self) -> Option<Instant> {
        let timeout = self.out.map(|out| out.since + REQUEST_TIMEOUT);
        let refusal_ends = self.refused.map(|(_, until)| until);
        let blink_ends = self.blink.as_ref().map(|(_, until)| *until);
        refusal_ends
            .into_iter()
            .chain(blink_ends)
            .chain(timeout)
            .min()
    }
}

#[cfg(test)]
mod tests;
