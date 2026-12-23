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

//! Switching, deleting and reordering scenes, and the preview they wait for.

use std::time::Duration;

use super::{block_saves, fixture};
use crate::scene::{Scene, SceneId};
use crate::scene_controller::{PREVIEW_RELEASE_WAIT, SceneError};

/// Leaves the fixture's scene the only one switched on.
async fn only_on(fixture: &super::Fixture) {
    for scene in fixture.config.write().await.scenes_mut().values_mut() {
        scene.enabled = scene.id == fixture.scene_id;
    }
}

async fn is_on(fixture: &super::Fixture, id: SceneId) -> bool {
    fixture.config.read().await.scenes()[&id].enabled
}

#[tokio::test(start_paused = true)]
async fn the_last_scene_on_may_be_switched_off_leaving_the_display_no_scene() {
    let (_temp, fixture) = fixture().await;
    only_on(&fixture).await;

    fixture
        .scenes
        .update_scene(fixture.scene_id, false, None)
        .await
        .expect("BUG: every scene may go off");

    let cycling = fixture
        .compositor
        .scene_cycling_lists
        .lock()
        .expect("BUG: recording compositor lock must not be poisoned")
        .last()
        .cloned();
    assert_eq!(
        (is_on(&fixture, fixture.scene_id).await, cycling),
        (false, Some(Vec::new()))
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn the_last_scene_on_may_be_deleted() {
    let (_temp, fixture) = fixture().await;
    only_on(&fixture).await;

    fixture
        .scenes
        .delete_scene(fixture.scene_id)
        .await
        .expect("BUG: every scene may be deleted");

    let gone = !fixture
        .config
        .read()
        .await
        .scenes()
        .contains_key(&fixture.scene_id);
    assert!(gone);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_scene_does_not_show_for_less_than_the_shortest_cycle() {
    let (_temp, fixture) = fixture().await;
    let too_short = Scene::MIN_CYCLE_DURATION / 2;

    let refused = fixture
        .scenes
        .update_scene(fixture.scene_id, true, Some(too_short))
        .await;

    let kept = fixture.config.read().await.scenes()[&fixture.scene_id].cycle_duration;
    assert_eq!((refused, kept), (Err(SceneError::CycleTooShort), None));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn switching_a_scene_keeps_how_long_it_shows() {
    let (_temp, fixture) = fixture().await;
    let shows_for = Scene::MIN_CYCLE_DURATION * 2;
    fixture
        .scenes
        .update_scene(fixture.scene_id, true, Some(shows_for))
        .await
        .expect("BUG: a long enough cycle is kept");

    fixture
        .scenes
        .switch_scene(fixture.scene_id, false)
        .await
        .expect("BUG: a scene may go off");

    let kept = fixture.config.read().await.scenes()[&fixture.scene_id].cycle_duration;
    assert_eq!(kept, Some(shows_for));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn the_default_cycle_is_no_shorter_than_the_shortest() {
    let (_temp, fixture) = fixture().await;
    let mut cycling = fixture.scenes.scene_cycling().await;
    cycling.automatic_cycling_default_duration = Scene::MIN_CYCLE_DURATION / 2;

    let refused = fixture.scenes.set_scene_cycling(cycling).await;

    assert_eq!(refused, Err(SceneError::CycleTooShort));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_delete_waits_for_a_preview_another_client_holds() {
    let (_temp, fixture) = fixture().await;
    let other = Scene::combined();
    fixture
        .config
        .write()
        .await
        .scenes_mut()
        .insert(other.id, other);
    let hold = fixture
        .scenes
        .begin_preview(fixture.scene_id)
        .await
        .expect("BUG: nothing else is previewed");
    let started = tokio::time::Instant::now();

    let (deleted, ()) = tokio::join!(fixture.scenes.delete_scene(fixture.scene_id), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(hold);
    },);

    assert_eq!(
        (deleted, started.elapsed() < PREVIEW_RELEASE_WAIT),
        (Ok(()), true),
        "the web app's preview and the Deck's delete go through one controller, so the release reaches the delete"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_second_preview_is_refused_while_one_is_open() {
    let (_temp, fixture) = fixture().await;
    let _hold = fixture
        .scenes
        .begin_preview(fixture.scene_id)
        .await
        .expect("BUG: nothing else is previewed");

    let refused = fixture.scenes.begin_preview(fixture.scene_id).await.err();

    assert_eq!(refused, Some(SceneError::PreviewBusy));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_reorder_shows_the_old_order_again() {
    let (temp, fixture) = fixture().await;
    let first = Scene::combined();
    let second = Scene::combined();
    let (first_id, second_id) = (first.id, second.id);
    {
        let mut config = fixture.config.write().await;
        config.scenes_mut().insert(first_id, first);
        config.scenes_mut().insert(second_id, second);
    }
    block_saves(&temp);
    let shown_before = fixture
        .compositor
        .scene_cycling_lists
        .lock()
        .expect("BUG: poisoned")
        .len();

    let refused = fixture.scenes.reorder_scene(second_id, 0).await;

    let lists = fixture
        .compositor
        .scene_cycling_lists
        .lock()
        .expect("BUG: poisoned")
        .clone();
    let shown_after: Vec<_> = lists[shown_before..]
        .last()
        .map(|layouts| {
            layouts
                .iter()
                .filter_map(|layout| layout.scene_id)
                .filter(|id| [first_id, second_id].contains(id))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        (refused, shown_after),
        (Err(SceneError::SaveFailed), vec![first_id, second_id])
    );
    fixture.coordinator.shutdown_widget_manager().await;
}
