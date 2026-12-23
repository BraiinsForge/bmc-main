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

use std::time::Duration;

use super::*;
use crate::compositor::SceneTicket;
use crate::compositor::testing::{ASYNC_TEST_TIMEOUT, RecordingCompositor, SceneMessage};
use crate::scene_controller::tests::{Fixture, fixture};

const TICKET: SceneTicket = SceneTicket(3);

fn spawn(fixture: &Fixture) {
    spawn_scene_management(
        Arc::clone(&fixture.compositor) as Arc<dyn Compositor>,
        Arc::clone(&fixture.scenes),
    );
}

/// Waits until the display has been told what `told` looks for, and returns all it was told.
async fn until(
    compositor: &RecordingCompositor,
    told: impl Fn(&[SceneMessage]) -> bool,
) -> Vec<SceneMessage> {
    let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
    loop {
        let messages = compositor.scene_messages();
        if told(&messages) {
            return messages;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the display was never told; it heard {messages:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn lists(messages: &[SceneMessage]) -> Vec<&[SceneListItem]> {
    messages
        .iter()
        .filter_map(|message| match message {
            SceneMessage::List(list) => Some(list.as_slice()),
            SceneMessage::Installed(..) | SceneMessage::Result { .. } => None,
        })
        .collect()
}

fn lists_scene(messages: &[SceneMessage], id: SceneId) -> bool {
    lists(messages)
        .last()
        .is_some_and(|list| list.iter().any(|scene| scene.id == id.to_string()))
}

#[tokio::test(start_paused = true)]
async fn an_edit_made_elsewhere_reaches_the_overlay() {
    let (_temp, fixture) = fixture().await;
    spawn(&fixture);
    until(&fixture.compositor, |told| !lists(told).is_empty()).await;
    // The web app's AddCombinedScene makes this call.
    let added_id = fixture
        .scenes
        .add_combined_scene()
        .await
        .expect("BUG: a combined scene is added");

    until(&fixture.compositor, |told| lists_scene(told, added_id)).await;
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_package_swap_lists_the_installed_widgets_again() {
    let (_temp, fixture) = fixture().await;
    spawn(&fixture);
    until(&fixture.compositor, |told| !lists(told).is_empty()).await;

    fixture.scenes.registry().remove(&fixture.widget_uid);

    until(&fixture.compositor, |told| {
        told.iter().rev().find_map(|message| match message {
            SceneMessage::Installed(widgets, _) => Some(widgets.is_empty()),
            SceneMessage::List(_) | SceneMessage::Result { .. } => None,
        }) == Some(true)
    })
    .await;
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_saved_scene_is_listed_once_before_the_answer_names_it() {
    let (_temp, fixture) = fixture().await;
    spawn(&fixture);
    let before = until(&fixture.compositor, |told| !lists(told).is_empty())
        .await
        .len();

    fixture
        .compositor
        .request_scene_management(SceneManagementCommand::Save {
            ticket: TICKET,
            scene_id: None,
            revision: 0,
            widgets: Vec::new(),
        });

    let told = until(&fixture.compositor, |told| {
        told.iter()
            .any(|message| matches!(message, SceneMessage::Result { .. }))
    })
    .await;
    let [
        SceneMessage::Installed(..),
        SceneMessage::List(list),
        SceneMessage::Result {
            ticket: TICKET,
            outcome: SceneOutcome::Ok,
            scene_id: Some(saved),
        },
    ] = &told[before..]
    else {
        panic!("expected one list, then an Ok naming the new scene; got {told:?}");
    };
    assert!(
        list.iter().any(|scene| scene.id == *saved),
        "the list sent ahead of the answer must hold the new scene"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_save_over_a_changed_scene_is_a_conflict() {
    let (_temp, fixture) = fixture().await;
    spawn(&fixture);
    until(&fixture.compositor, |told| !lists(told).is_empty()).await;
    let stale = revision(&fixture.config.read().await.scenes()[&fixture.scene_id]).wrapping_add(1);

    fixture
        .compositor
        .request_scene_management(SceneManagementCommand::Save {
            ticket: TICKET,
            scene_id: Some(fixture.scene_id.to_string()),
            revision: stale,
            widgets: Vec::new(),
        });

    let told = until(&fixture.compositor, |told| {
        told.iter()
            .any(|message| matches!(message, SceneMessage::Result { .. }))
    })
    .await;
    assert_eq!(
        told.last(),
        Some(&SceneMessage::Result {
            ticket: TICKET,
            outcome: SceneOutcome::Conflict,
            scene_id: None,
        })
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_delete_during_a_web_preview_is_busy() {
    let (_temp, fixture) = fixture().await;
    let _preview = fixture
        .scenes
        .begin_preview(fixture.scene_id)
        .await
        .expect("BUG: the scene may be previewed");
    spawn(&fixture);
    until(&fixture.compositor, |told| !lists(told).is_empty()).await;

    fixture
        .compositor
        .request_scene_management(SceneManagementCommand::Delete {
            ticket: TICKET,
            scene_id: fixture.scene_id.to_string(),
        });

    let told = until(&fixture.compositor, |told| {
        told.iter()
            .any(|message| matches!(message, SceneMessage::Result { .. }))
    })
    .await;
    assert_eq!(
        told.last(),
        Some(&SceneMessage::Result {
            ticket: TICKET,
            outcome: SceneOutcome::Busy,
            scene_id: None,
        })
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[test]
fn a_refusal_keeps_what_the_owner_can_do_about_it() {
    let outcomes = [
        SceneError::PreviewBusy,
        SceneError::WidgetNotInstalled(uuid::Uuid::nil()),
        SceneError::Occupied,
        SceneError::SaveFailed,
    ]
    .map(|error| outcome_of(&error));

    assert_eq!(
        outcomes,
        [
            SceneOutcome::Busy,
            SceneOutcome::Unavailable,
            SceneOutcome::Invalid,
            SceneOutcome::Failed,
        ]
    );
}

#[test]
fn a_malformed_id_names_no_scene() {
    assert_eq!(parse_id("not-a-uuid"), Err(SceneOutcome::NotFound));
}
