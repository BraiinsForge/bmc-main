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

//! Server state and dispatch for `deck_scene_management_v1`.
//!
//! Keeps the lists bmc sent last, to replay them on bind,
//! buffers the overlay's requests as [`SceneManagementCommand`]s,
//! and holds who asked until bmc answers.

use std::collections::HashMap;
use std::sync::Mutex;

use ::deck_scene_management_v1::server::deck_scene_layout_v1::{self, DeckSceneLayoutV1};
use ::deck_scene_management_v1::server::deck_scene_management_v1::{
    self, DeckSceneManagementV1, Outcome as WireOutcome, Size as WireSize,
};
use bmc::compositor::{
    InstalledWidgetItem, SceneLayoutWidget, SceneListItem, SceneManagementCommand, SceneOutcome,
    SceneTicket, SlotGrid, WidgetSize,
};
use bmc_platform::HardwareProfile;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::state::CompositorState;
use super::wire_text::wire_text;

/// Who sent a request bmc has not answered yet, and the serial they chose for it.
#[derive(Debug)]
struct Asker {
    resource: DeckSceneManagementV1,
    serial: u32,
}

/// The widgets a client has added to a layout so far.
#[derive(Debug, Default)]
pub struct LayoutDraft {
    widgets: Vec<SceneLayoutWidget>,
    /// A widget named a size this compositor does not know.
    unknown_size: bool,
}

#[derive(Debug, Default)]
pub struct SceneManagementState {
    resources: Vec<DeckSceneManagementV1>,
    /// `None` until bmc sends the first list.
    scenes: Option<Vec<SceneListItem>>,
    /// `None` until bmc sends the first list.
    installed: Option<(Vec<InstalledWidgetItem>, usize)>,
    pending_commands: Vec<SceneManagementCommand>,
    askers: HashMap<SceneTicket, Asker>,
    next_ticket: u64,
}

impl SceneManagementState {
    /// Record the scene list and send it to every client.
    pub fn set_scenes(&mut self, scenes: Vec<SceneListItem>) {
        self.resources.retain(Resource::is_alive);
        for resource in &self.resources {
            send_scenes(resource, &scenes);
        }
        self.scenes = Some(scenes);
    }

    /// Record the installed widgets and the room for more, and send them to every client.
    pub fn set_installed_widgets(&mut self, widgets: Vec<InstalledWidgetItem>, widget_room: usize) {
        self.resources.retain(Resource::is_alive);
        for resource in &self.resources {
            send_installed(resource, &widgets, widget_room);
        }
        self.installed = Some((widgets, widget_room));
    }

    /// Answer the request `ticket` names, if the client that asked is still there.
    pub fn scene_result(
        &mut self,
        ticket: SceneTicket,
        outcome: SceneOutcome,
        scene_id: Option<String>,
    ) {
        let Some(Asker { resource, serial }) = self.askers.remove(&ticket) else {
            tracing::warn!(
                ?ticket,
                "dropping an answer about scenes nobody is waiting for"
            );
            return;
        };
        if resource.is_alive() {
            resource.scene_result(serial, wire_outcome(outcome), scene_id.map(wire_text));
        }
    }

    pub fn drain_commands(&mut self) -> Vec<SceneManagementCommand> {
        std::mem::take(&mut self.pending_commands)
    }

    /// Answer a command bmc never received, so its overlay is not left waiting.
    pub fn refuse_undelivered(&mut self, command: &SceneManagementCommand) {
        if let Some(ticket) = command.ticket() {
            self.scene_result(ticket, SceneOutcome::Failed, None);
        }
    }

    fn hold_asker(&mut self, resource: &DeckSceneManagementV1, serial: u32) -> SceneTicket {
        let ticket = SceneTicket(self.next_ticket);
        self.next_ticket += 1;
        let asker = Asker {
            resource: resource.clone(),
            serial,
        };
        self.askers.insert(ticket, asker);
        ticket
    }
}

fn wire_outcome(outcome: SceneOutcome) -> WireOutcome {
    match outcome {
        SceneOutcome::Ok => WireOutcome::Ok,
        SceneOutcome::NotFound => WireOutcome::NotFound,
        SceneOutcome::Busy => WireOutcome::Busy,
        SceneOutcome::CapacityFull => WireOutcome::CapacityFull,
        SceneOutcome::Conflict => WireOutcome::Conflict,
        SceneOutcome::Unavailable => WireOutcome::Unavailable,
        SceneOutcome::Invalid => WireOutcome::Invalid,
        SceneOutcome::Failed => WireOutcome::Failed,
    }
}

fn wire_size(size: WidgetSize) -> WireSize {
    match size {
        WidgetSize::Small => WireSize::Small,
        WidgetSize::Medium => WireSize::Medium,
        WidgetSize::Large => WireSize::Large,
        WidgetSize::Full => WireSize::Full,
    }
}

/// `None` for a size this compositor does not know.
fn widget_size(size: WEnum<WireSize>) -> Option<WidgetSize> {
    match size {
        WEnum::Value(WireSize::Small) => Some(WidgetSize::Small),
        WEnum::Value(WireSize::Medium) => Some(WidgetSize::Medium),
        WEnum::Value(WireSize::Large) => Some(WidgetSize::Large),
        WEnum::Value(WireSize::Full) => Some(WidgetSize::Full),
        // The wire enum is non-exhaustive.
        WEnum::Value(_) | WEnum::Unknown(_) => None,
    }
}

/// A grid row or column as bmc takes it: past `u8` it is off any grid, which bmc refuses.
fn grid_axis(value: u32) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}

fn send_installed(
    resource: &DeckSceneManagementV1,
    widgets: &[InstalledWidgetItem],
    widget_room: usize,
) {
    resource.installed_widgets_begin();
    for widget in widgets {
        let sizes = widget
            .sizes
            .iter()
            .fold(0, |bits, &size| bits | (1 << u32::from(wire_size(size))));
        resource.installed_widget(
            wire_text(widget.widget_type.as_str()),
            wire_text(widget.name.as_str()),
            sizes,
        );
    }
    resource.installed_widgets_done(u32::try_from(widget_room).unwrap_or(u32::MAX));
}

fn send_scenes(resource: &DeckSceneManagementV1, scenes: &[SceneListItem]) {
    resource.scenes_begin();
    for scene in scenes {
        resource.scene(
            wire_text(scene.id.as_str()),
            scene.revision,
            u32::from(scene.enabled),
            u32::from(scene.current),
        );
        for widget in &scene.widgets {
            resource.scene_widget(
                wire_text(widget.id.as_str()),
                wire_text(widget.widget_type.as_str()),
                wire_text(widget.name.as_str()),
                wire_size(widget.size),
                u32::from(widget.row),
                u32::from(widget.col),
            );
        }
    }
    resource.scenes_done();
}

impl GlobalDispatch<DeckSceneManagementV1, SlotGrid> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckSceneManagementV1>,
        grid: &SlotGrid,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        resource.slot_grid(
            u32::try_from(grid.columns).unwrap_or(u32::MAX),
            u32::try_from(grid.rows).unwrap_or(u32::MAX),
        );
        if let Some((widgets, widget_room)) = &state.scene_management.installed {
            send_installed(&resource, widgets, *widget_room);
        }
        if let Some(scenes) = &state.scene_management.scenes {
            send_scenes(&resource, scenes);
        }
        state.scene_management.resources.push(resource);
    }
}

impl Dispatch<DeckSceneManagementV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckSceneManagementV1,
        request: deck_scene_management_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use deck_scene_management_v1::Request;
        let scenes = &mut state.scene_management;
        let command = match request {
            Request::ListScenes => SceneManagementCommand::List,
            Request::SetSceneEnabled {
                serial,
                scene_id,
                enabled,
            } => SceneManagementCommand::SetEnabled {
                ticket: scenes.hold_asker(resource, serial),
                scene_id,
                enabled: enabled != 0,
            },
            Request::MoveScene {
                serial,
                scene_id,
                to_index,
            } => SceneManagementCommand::Move {
                ticket: scenes.hold_asker(resource, serial),
                scene_id,
                to_index: usize::try_from(to_index).unwrap_or(usize::MAX),
            },
            Request::CreateLayout { id } => {
                data_init.init(id, Mutex::new(LayoutDraft::default()));
                return;
            }
            Request::SaveScene {
                serial,
                scene_id,
                revision,
                layout,
            } => {
                let draft = layout
                    .data::<Mutex<LayoutDraft>>()
                    .expect("BUG: every layout is made with its draft")
                    .lock()
                    .expect("BUG: layout draft lock poisoned");
                if draft.unknown_size {
                    tracing::warn!(serial, "refusing a scene save naming an unknown size");
                    resource.scene_result(serial, WireOutcome::Failed, None);
                    return;
                }
                let widgets = draft.widgets.clone();
                drop(draft);
                SceneManagementCommand::Save {
                    ticket: scenes.hold_asker(resource, serial),
                    scene_id,
                    revision,
                    widgets,
                }
            }
            Request::DeleteScene { serial, scene_id } => SceneManagementCommand::Delete {
                ticket: scenes.hold_asker(resource, serial),
                scene_id,
            },
            Request::Destroy => {
                scenes.resources.retain(|r| r != resource);
                return;
            }
            other => {
                tracing::warn!("Unknown deck_scene_management_v1 request: {other:?}");
                return;
            }
        };
        scenes.pending_commands.push(command);
    }
}

impl Dispatch<DeckSceneLayoutV1, Mutex<LayoutDraft>> for CompositorState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &DeckSceneLayoutV1,
        request: deck_scene_layout_v1::Request,
        draft: &Mutex<LayoutDraft>,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use deck_scene_layout_v1::Request;
        match request {
            Request::AddWidget {
                widget_id,
                widget_type,
                size,
                row,
                col,
            } => {
                let mut draft = draft.lock().expect("BUG: layout draft lock poisoned");
                match widget_size(size) {
                    Some(size) => draft.widgets.push(SceneLayoutWidget {
                        id: widget_id,
                        widget_type,
                        size,
                        row: grid_axis(row),
                        col: grid_axis(col),
                    }),
                    None => draft.unknown_size = true,
                }
            }
            Request::Destroy => {}
            other => tracing::warn!("Unknown deck_scene_layout_v1 request: {other:?}"),
        }
    }
}

/// Advertise the `deck_scene_management_v1` global where the display has a slot grid,
/// so a client that binds it knows scenes can be laid out here.
pub fn create_global(display: &DisplayHandle, profile: &HardwareProfile) {
    if let Some(grid) = profile.capabilities().slot_grid {
        display.create_global::<CompositorState, DeckSceneManagementV1, SlotGrid>(
            DeckSceneManagementV1::interface().version,
            grid,
        );
    }
}

#[cfg(test)]
mod tests;
