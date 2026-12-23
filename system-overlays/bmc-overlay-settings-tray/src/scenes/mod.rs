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

//! What the scene list remembers between frames, and what its taps ask bmc for.

pub(crate) mod editor;

use std::time::{Duration, Instant};

use bmc_system_overlay::{
    InstalledWidget, ListedScene, SceneManagementRequest, SceneOutcome, SceneResult, SlotGrid,
};

use self::editor::{EditorAnswer, EditorTap, SceneEditor};

use crate::alarms::REQUEST_TIMEOUT;
use crate::ui::settings::scenes::{
    PendingSwitch, Refusal, RefusedSwitch, Reorder, SceneListView, current_page, shows_on,
};

pub const PAGE_SIZE: usize = 5;
pub const PAGE_UP_KEY: &str = "scenes_page_up";
pub const PAGE_DOWN_KEY: &str = "scenes_page_down";
/// The header's Reorder, which reads Done while reordering.
pub const REORDER_KEY: &str = "scenes_reorder";
pub const MOVE_UP_KEY: &str = "scenes_move_up";
pub const MOVE_DOWN_KEY: &str = "scenes_move_down";
pub const MOVE_TO_TOP_KEY: &str = "scenes_move_to_top";
pub const MOVE_TO_BOTTOM_KEY: &str = "scenes_move_to_bottom";
/// The header's New scene, which opens the editor on a scene still to make.
pub const NEW_SCENE_KEY: &str = "scenes_new";
const ROW_KEY_PREFIX: &str = "scene_row:";
const SWITCH_KEY_PREFIX: &str = "scene_switch:";
const REFUSAL_SHOWS_FOR: Duration = Duration::from_secs(3);
/// How long the scene just edited stands out in the list.
const HIGHLIGHT_FOR: Duration = Duration::from_secs(3);

/// The touch key of the row that opens the editor on scene `id`, or selects it while reordering.
#[must_use]
pub fn row_key(id: &str) -> String {
    format!("{ROW_KEY_PREFIX}{id}")
}

#[must_use]
pub fn switch_key(id: &str) -> String {
    format!("{SWITCH_KEY_PREFIX}{id}")
}

/// The pages `scenes` scenes take; an empty list still shows one.
#[must_use]
pub fn page_count(scenes: usize) -> usize {
    scenes.div_ceil(PAGE_SIZE).max(1)
}

/// The page, counted from 0, that shows the scene at `index`.
#[must_use]
pub fn page_of(index: usize) -> usize {
    index.div_euclid(PAGE_SIZE)
}

/// A switch turned here that bmc has not answered yet.
#[derive(Debug, Clone)]
struct Switching {
    serial: u32,
    switch: PendingSwitch,
    since: Instant,
}

#[derive(Debug, Clone)]
struct ShownRefusal {
    switch: RefusedSwitch,
    until: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct Scenes {
    /// The page shown, counted from 0.
    page: usize,
    reorder: Option<Reorder>,
    switching: Vec<Switching>,
    refused: Vec<ShownRefusal>,
    /// The move bmc has not answered yet, after which the page follows the selection.
    moving: Option<u32>,
    /// The serial the last request went out under.
    serial: u32,
    /// Whether the next list turns to the scene on screen, as the page opens; a page turn here ends it.
    follow_current: bool,
    /// The editor, while it is open over the list.
    editor: Option<SceneEditor>,
    /// The scene the editor left, standing out until then.
    highlight: Option<(String, Instant)>,
}

impl Scenes {
    /// A visit to the page: it starts on the scene on screen, out of reorder mode.
    pub(crate) fn open(&mut self, scenes: Option<&[ListedScene]>) {
        self.start_over();
        self.follow_current = true;
        self.page = scenes.map_or(0, current_page);
    }

    /// A new visit to the tray, which leaves reorder mode.
    pub(crate) fn start_over(&mut self) {
        self.reorder = None;
        self.editor = None;
    }

    pub(crate) fn ripples(key: &str) -> bool {
        matches!(
            key,
            PAGE_UP_KEY
                | PAGE_DOWN_KEY
                | REORDER_KEY
                | MOVE_UP_KEY
                | MOVE_DOWN_KEY
                | MOVE_TO_TOP_KEY
                | MOVE_TO_BOTTOM_KEY
                | NEW_SCENE_KEY
        ) || key.starts_with(ROW_KEY_PREFIX)
            || key.starts_with(editor::KEY_PREFIX)
    }

    /// A complete list from bmc. A switch turned here keeps the state it was turned to
    /// until bmc answers, as a list sent for an earlier request can still be on its way.
    pub(crate) fn on_list(&mut self, scenes: &[ListedScene]) {
        let listed = |id: &str| scenes.iter().any(|scene| scene.id == id);
        self.switching.retain(|out| listed(&out.switch.id));
        if let Some(reorder) = self.reorder.as_mut() {
            reorder.selected = reorder.selected.take().filter(|id| listed(id));
        }
        if self.follow_current {
            self.follow_current = false;
            self.page = current_page(scenes);
        }
        self.page = self.page.min(page_count(scenes.len()) - 1);
        if let Some(editor) = self.editor.as_ref()
            && !editor.on_list(scenes)
        {
            self.editor = None;
        }
    }

    /// bmc's answer to one of our requests, with `scenes` the list it sent ahead of it.
    pub(crate) fn on_result(&mut self, result: &SceneResult, scenes: &[ListedScene], now: Instant) {
        if let Some(editor) = self.editor.as_mut() {
            match editor.on_result(result, scenes, now) {
                EditorAnswer::Stay => {}
                EditorAnswer::Saved(id) => self.leave_editor(Some(id), scenes, now),
                EditorAnswer::Gone => self.editor = None,
            }
        }
        if let Some(index) = self
            .switching
            .iter()
            .position(|out| out.serial == result.serial)
        {
            let PendingSwitch { id, enabled } = self.switching.remove(index).switch;
            let refusal = match result.outcome {
                // A scene gone while the request was out leaves nothing to say.
                SceneOutcome::Ok | SceneOutcome::NotFound => None,
                SceneOutcome::Busy => Some(Refusal::Busy),
                SceneOutcome::CapacityFull => Some(Refusal::CapacityFull),
                // A switch changes no layout, so these name nothing the owner could act on.
                SceneOutcome::Conflict
                | SceneOutcome::Unavailable
                | SceneOutcome::Invalid
                | SceneOutcome::Failed => Some(Refusal::Failed { enabled }),
            };
            if let Some(refusal) = refusal {
                self.refuse(id, refusal, now);
            }
        }
        if self.moving == Some(result.serial) {
            self.moving = None;
            if let Some(index) = self.selected_index(scenes) {
                self.page = page_of(index);
            }
        }
    }

    /// Closes the editor, turning to the scene `edited` and pointing it out a while.
    fn leave_editor(&mut self, edited: Option<String>, scenes: &[ListedScene], now: Instant) {
        self.editor = None;
        if let Some(id) = edited
            && let Some(index) = scenes.iter().position(|scene| scene.id == id)
        {
            self.follow_current = false;
            self.page = page_of(index);
            self.highlight = Some((id, now + HIGHLIGHT_FOR));
        }
    }

    fn refuse(&mut self, id: String, refusal: Refusal, now: Instant) {
        self.refused.retain(|shown| shown.switch.id != id);
        self.refused.push(ShownRefusal {
            switch: RefusedSwitch { id, refusal },
            until: now + REFUSAL_SHOWS_FOR,
        });
    }

    fn selected_index(&self, scenes: &[ListedScene]) -> Option<usize> {
        let id = self.reorder.as_ref()?.selected.as_deref()?;
        scenes.iter().position(|scene| scene.id == id)
    }

    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    /// What a tap on `key` asks bmc for, with `scenes`, `installed` and `grid` as bmc last
    /// sent them; `None` for a tap handled here, such as a page turn or a selection.
    pub(crate) fn tap(
        &mut self,
        key: &str,
        scenes: &[ListedScene],
        installed: &[InstalledWidget],
        widget_room: Option<usize>,
        grid: SlotGrid,
        now: Instant,
    ) -> Option<SceneManagementRequest> {
        if let Some(editor) = self.editor.as_mut() {
            let serial = self.serial.wrapping_add(1);
            return match editor.tap(key, installed, widget_room, serial, now) {
                EditorTap::Stay(request) => {
                    if request.is_some() {
                        self.serial = serial;
                    }
                    request
                }
                EditorTap::Leave(edited) => {
                    self.leave_editor(edited, scenes, now);
                    None
                }
            };
        }
        match key {
            NEW_SCENE_KEY => {
                self.reorder = None;
                self.editor = Some(SceneEditor::new_scene(grid));
                None
            }
            PAGE_UP_KEY => {
                self.follow_current = false;
                self.page = self.page.saturating_sub(1);
                None
            }
            PAGE_DOWN_KEY => {
                self.follow_current = false;
                if self.page + 1 < page_count(scenes.len()) {
                    self.page += 1;
                }
                None
            }
            REORDER_KEY => {
                self.reorder = match self.reorder {
                    Some(_) => None,
                    None => Some(Reorder::default()),
                };
                None
            }
            MOVE_UP_KEY | MOVE_DOWN_KEY | MOVE_TO_TOP_KEY | MOVE_TO_BOTTOM_KEY => {
                self.move_selected(key, scenes)
            }
            key => {
                if let Some(id) = key.strip_prefix(ROW_KEY_PREFIX) {
                    return self.tap_row(id, scenes, grid);
                }
                let id = key.strip_prefix(SWITCH_KEY_PREFIX)?;
                self.tap_switch(id, scenes, now)
            }
        }
    }

    /// Selects the scene while reordering, and opens the editor on it otherwise.
    fn tap_row(
        &mut self,
        id: &str,
        scenes: &[ListedScene],
        grid: SlotGrid,
    ) -> Option<SceneManagementRequest> {
        let scene = scenes.iter().find(|scene| scene.id == id)?;
        match self.reorder.as_mut() {
            Some(reorder) => reorder.selected = Some(id.to_owned()),
            None => self.editor = Some(SceneEditor::existing(scene, grid)),
        }
        None
    }

    /// Turns the switch and asks bmc to switch the scene to match.
    fn tap_switch(
        &mut self,
        id: &str,
        scenes: &[ListedScene],
        now: Instant,
    ) -> Option<SceneManagementRequest> {
        if self.reorder.is_some() {
            return None;
        }
        let pending = self.pending();
        let scene = scenes.iter().find(|scene| scene.id == id)?;
        let enabled = !shows_on(&pending, scene);
        let serial = self.next_serial();
        self.switching.retain(|out| out.switch.id != id);
        self.switching.push(Switching {
            serial,
            switch: PendingSwitch {
                id: id.to_owned(),
                enabled,
            },
            since: now,
        });
        self.refused.retain(|shown| shown.switch.id != id);
        Some(SceneManagementRequest::SetEnabled {
            serial,
            id: id.to_owned(),
            enabled,
        })
    }

    fn move_selected(
        &mut self,
        key: &str,
        scenes: &[ListedScene],
    ) -> Option<SceneManagementRequest> {
        let index = self.selected_index(scenes)?;
        let last = scenes.len() - 1;
        let to_index = match key {
            MOVE_UP_KEY => index.checked_sub(1)?,
            MOVE_DOWN_KEY => (index < last).then_some(index + 1)?,
            MOVE_TO_TOP_KEY => 0,
            _ => last,
        };
        if to_index == index {
            return None;
        }
        let serial = self.next_serial();
        self.moving = Some(serial);
        Some(SceneManagementRequest::Move {
            serial,
            id: scenes[index].id.clone(),
            to_index: u32::try_from(to_index).ok()?,
        })
    }

    fn pending(&self) -> Vec<PendingSwitch> {
        self.switching
            .iter()
            .map(|out| out.switch.clone())
            .collect()
    }

    /// Moves on to `now`: drops the refusals whose time is up,
    /// and lets go of a switch bmc never answered, so the list shows it as bmc has it.
    pub(crate) fn tick(&mut self, now: Instant) {
        if let Some(editor) = self.editor.as_mut() {
            editor.tick(now);
        }
        self.refused.retain(|shown| now < shown.until);
        self.highlight.take_if(|(_, until)| *until <= now);
        self.switching.retain(|out| {
            let waiting = now < out.since + REQUEST_TIMEOUT;
            if !waiting {
                tracing::warn!(
                    id = out.switch.id,
                    "no answer to a scene switch; showing the list as bmc sent it"
                );
            }
            waiting
        });
    }

    /// When what the list shows next changes with time alone.
    pub(crate) fn next_wake(&self) -> Option<Instant> {
        let refusals = self.refused.iter().map(|shown| shown.until);
        let timeouts = self.switching.iter().map(|out| out.since + REQUEST_TIMEOUT);
        let editor = self.editor.as_ref().and_then(SceneEditor::next_wake);
        let highlight = self.highlight.as_ref().map(|(_, until)| *until);
        refusals
            .chain(timeouts)
            .chain(editor)
            .chain(highlight)
            .min()
    }

    pub(crate) fn editor_view(
        &self,
    ) -> Option<crate::ui::settings::scenes::editor::SceneEditorView> {
        self.editor.as_ref().map(SceneEditor::view)
    }

    pub(crate) fn view(&self) -> SceneListView {
        SceneListView {
            page: self.page,
            highlighted: self.highlight.as_ref().map(|(id, _)| id.clone()),
            reorder: self.reorder.clone(),
            switching: self.pending(),
            refused: self
                .refused
                .iter()
                .map(|shown| shown.switch.clone())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests;
