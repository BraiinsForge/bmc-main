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

//! Lists the scenes to the overlay that manages them, and carries out the changes it asks for.
//!
//! The overlay speaks `deck_scene_management_v1`; the compositor relays it as [`SceneManagementCommand`]s.

use std::sync::Arc;

use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::{broadcast, watch};
use tracing::{info, warn};
use uuid::Uuid;

use crate::compositor::{
    ActiveScene, Compositor, InstalledWidgetItem, SceneLayoutWidget, SceneListItem,
    SceneListWidget, SceneManagementCommand, SceneOutcome, WidgetSize,
};
use crate::config::WidgetSceneMap;
use crate::scene::{Scene, SceneId, WidgetId, WidgetPosition};
use crate::scene_controller::{LayoutTarget, LayoutWidget, SceneController, SceneError, revision};

/// Send the scene list now and after every change to the scenes or the installed widgets,
/// whoever made it, and whenever the scene on screen changes;
/// answer each request after the list it caused.
pub(crate) fn spawn_scene_management(
    compositor: Arc<dyn Compositor>,
    scenes: Arc<SceneController>,
) {
    let mut commands = compositor.scene_management_receiver();
    let mut active = compositor.active_scene_watch();
    let mut installed = scenes.subscribe_installed();
    tokio::spawn(async move {
        let mut changes = scenes.subscribe_scenes().await;
        let mut changes_open = true;
        send_list(&*compositor, &scenes, &mut active).await;
        loop {
            tokio::select! {
                Ok(()) = active.changed() => send_list(&*compositor, &scenes, &mut active).await,
                Ok(()) = installed.changed() => send_list(&*compositor, &scenes, &mut active).await,
                change = changes.recv(), if changes_open => match change {
                    Ok(_) | Err(RecvError::Lagged(_)) => {
                        send_list(&*compositor, &scenes, &mut active).await;
                    }
                    Err(RecvError::Closed) => changes_open = false,
                },
                Some(command) = commands.recv() => {
                    let ticket = command.ticket();
                    let (outcome, saved) = match apply(&scenes, command).await {
                        Ok(saved) => (SceneOutcome::Ok, saved),
                        Err(outcome) => (outcome, None),
                    };
                    drain(&mut changes);
                    send_list(&*compositor, &scenes, &mut active).await;
                    if let Some(ticket) = ticket
                        && let Err(e) = compositor.answer_scene_request(
                            ticket,
                            outcome,
                            saved.map(|id| id.to_string()),
                        )
                    {
                        warn!("answer_scene_request failed: {e}");
                    }
                }
                else => break,
            }
        }
        info!("scene requests closed; scene management exiting");
    });
}

/// Drops the changes a request made, which the list sent ahead of its answer shows.
fn drain(changes: &mut broadcast::Receiver<WidgetSceneMap>) {
    while !matches!(
        changes.try_recv(),
        Err(TryRecvError::Empty | TryRecvError::Closed)
    ) {}
}

async fn send_list(
    compositor: &dyn Compositor,
    scenes: &SceneController,
    active: &mut watch::Receiver<Option<ActiveScene>>,
) {
    let current = active
        .borrow_and_update()
        .as_ref()
        .map(|active| active.scene_id);
    let installed = scenes
        .installed_widgets()
        .into_iter()
        .map(|widget| InstalledWidgetItem {
            widget_type: widget.uid.to_string(),
            name: widget.name,
            sizes: widget.sizes,
        })
        .collect();
    if let Err(e) = compositor.broadcast_installed_widgets(installed, scenes.widget_room().await) {
        warn!("broadcast_installed_widgets failed: {e}");
    }
    let list = scenes
        .scenes()
        .await
        .iter()
        .map(|scene| list_item(scenes, scene, current))
        .collect();
    if let Err(e) = compositor.broadcast_scenes(list) {
        warn!("broadcast_scenes failed: {e}");
    }
}

fn list_item(scenes: &SceneController, scene: &Scene, current: Option<SceneId>) -> SceneListItem {
    SceneListItem {
        id: scene.id.to_string(),
        revision: revision(scene),
        widgets: scene
            .widgets
            .values()
            .map(|widget| SceneListWidget {
                id: widget.id.to_string(),
                widget_type: widget.widget_type_id.to_string(),
                name: scenes.widget_name(&widget.widget_type_id).unwrap_or_default(),
                size: WidgetSize::try_from(&widget.placement).unwrap_or_else(|_| {
                    warn!(placement = ?widget.placement, "a placed widget spans slots no size names");
                    WidgetSize::Full
                }),
                row: widget.position.row,
                col: widget.position.col,
            })
            .collect(),
        enabled: scene.enabled,
        current: current == Some(scene.id),
    }
}

/// Carry out what the overlay asked for, returning the scene it saved, if any.
async fn apply(
    scenes: &SceneController,
    command: SceneManagementCommand,
) -> Result<Option<SceneId>, SceneOutcome> {
    let done = match command {
        SceneManagementCommand::List => return Ok(None),
        SceneManagementCommand::SetEnabled {
            scene_id, enabled, ..
        } => {
            scenes
                .switch_scene(parse_id(&scene_id)?.into(), enabled)
                .await
        }
        SceneManagementCommand::Move {
            scene_id, to_index, ..
        } => {
            scenes
                .reorder_scene(parse_id(&scene_id)?.into(), to_index)
                .await
        }
        SceneManagementCommand::Save {
            scene_id,
            revision,
            widgets,
            ..
        } => {
            let target = match scene_id {
                None => LayoutTarget::New,
                Some(id) => LayoutTarget::Existing {
                    id: parse_id(&id)?.into(),
                    revision,
                },
            };
            let widgets = widgets
                .iter()
                .map(layout_widget)
                .collect::<Result<_, _>>()?;
            return scenes
                .save_layout(target, widgets)
                .await
                .map(Some)
                .map_err(|error| outcome_of(&error));
        }
        SceneManagementCommand::Delete { scene_id, .. } => {
            scenes.delete_scene(parse_id(&scene_id)?.into()).await
        }
    };
    done.map(|()| None).map_err(|error| outcome_of(&error))
}

fn layout_widget(widget: &SceneLayoutWidget) -> Result<LayoutWidget, SceneOutcome> {
    Ok(LayoutWidget {
        id: widget
            .id
            .as_deref()
            .map(parse_id)
            .transpose()?
            .map(WidgetId::from),
        widget_type: parse_id(&widget.widget_type)?,
        size: widget.size,
        position: WidgetPosition {
            row: widget.row,
            col: widget.col,
        },
    })
}

fn parse_id(id: &str) -> Result<Uuid, SceneOutcome> {
    Uuid::parse_str(id).map_err(|_| {
        warn!(id, "an overlay named a scene or widget by a malformed id");
        SceneOutcome::NotFound
    })
}

fn outcome_of(error: &SceneError) -> SceneOutcome {
    warn!(%error, "refused an overlay's scene request");
    match error {
        SceneError::SceneNotFound(_) | SceneError::WidgetNotFound(_) => SceneOutcome::NotFound,
        SceneError::Reloading | SceneError::Previewed | SceneError::PreviewBusy => {
            SceneOutcome::Busy
        }
        SceneError::OverCapacity => SceneOutcome::CapacityFull,
        SceneError::Conflict => SceneOutcome::Conflict,
        SceneError::WidgetNotInstalled(_)
        | SceneError::SizeNotSupported
        | SceneError::WidgetLacksSize(_) => SceneOutcome::Unavailable,
        SceneError::OutOfBounds
        | SceneError::Occupied
        | SceneError::WidgetTwice(_)
        | SceneError::WidgetTypeChanged(_)
        | SceneError::PositionPastEnd { .. }
        | SceneError::NoSlotGrid
        | SceneError::CycleTooShort
        | SceneError::FullScreenWidgetRemoved
        | SceneError::FullScreenWidgetMoved
        | SceneError::FullScreenWidgetResized => SceneOutcome::Invalid,
        SceneError::SaveFailed
        | SceneError::DefaultsRefused(_)
        | SceneError::PictureMissing(_)
        | SceneError::ParamsRefused(_)
        | SceneError::CredentialsRefused(_)
        | SceneError::PicturesGone(_) => SceneOutcome::Failed,
    }
}

#[cfg(test)]
mod tests;
