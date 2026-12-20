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

//! Taking a widget off every scene it is on.

use super::params_version::{Fixture, fixture};
use crate::scene;
use uuid::Uuid;

fn tile(widget_uid: Uuid) -> scene::Widget {
    scene::Widget::new(
        widget_uid,
        std::collections::BTreeMap::new(),
        scene::WidgetPosition { row: 0, col: 0 },
        scene::WidgetPlacement::Fullscreen,
    )
}

async fn put_scene(
    fixture: &Fixture,
    kind: scene::SceneKind,
    tiles: impl IntoIterator<Item = Uuid>,
) -> scene::SceneId {
    let mut scene = scene::Scene::combined();
    scene.kind = kind;
    for uid in tiles {
        let widget = tile(uid);
        scene.widgets.insert(widget.id, widget);
    }
    let id = scene.id;
    fixture.config.write().await.scenes_mut().insert(id, scene);
    id
}

/// The fixture's own scene is an empty Combined one, which no test wants.
async fn drop_fixture_scene(fixture: &Fixture) {
    fixture
        .config
        .write()
        .await
        .scenes_mut()
        .shift_remove(&fixture.scene_id);
}

async fn uids_on(fixture: &Fixture, scene_id: scene::SceneId) -> Option<Vec<Uuid>> {
    fixture
        .config
        .read()
        .await
        .scenes()
        .get(&scene_id)
        .map(|scene| scene.widgets.values().map(|w| w.widget_type_id).collect())
}

#[tokio::test(start_paused = true)]
async fn a_fullscreen_scene_of_the_widget_is_removed() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let scene_id = put_scene(&fixture, scene::SceneKind::Fullscreen, [fixture.widget_uid]).await;

    let touched = fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await;

    assert_eq!((touched, uids_on(&fixture, scene_id).await), (Ok(1), None));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_combined_scene_keeps_its_other_widgets() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let other = Uuid::new_v4();
    let scene_id = put_scene(
        &fixture,
        scene::SceneKind::Combined,
        [fixture.widget_uid, other],
    )
    .await;

    fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await
        .expect("BUG: the scenes save");

    assert_eq!(uids_on(&fixture, scene_id).await, Some(vec![other]));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_combined_scene_left_empty_is_removed() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let scene_id = put_scene(&fixture, scene::SceneKind::Combined, [fixture.widget_uid]).await;

    fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await
        .expect("BUG: the scenes save");

    assert_eq!(uids_on(&fixture, scene_id).await, None);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn every_instance_in_a_scene_is_removed() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let other = Uuid::new_v4();
    let scene_id = put_scene(
        &fixture,
        scene::SceneKind::Combined,
        [fixture.widget_uid, other, fixture.widget_uid],
    )
    .await;

    fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await
        .expect("BUG: the scenes save");

    assert_eq!(uids_on(&fixture, scene_id).await, Some(vec![other]));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn other_widgets_scenes_are_untouched() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let other = Uuid::new_v4();
    let fullscreen = put_scene(&fixture, scene::SceneKind::Fullscreen, [other]).await;
    let combined = put_scene(&fixture, scene::SceneKind::Combined, [other]).await;
    let empty = put_scene(&fixture, scene::SceneKind::Combined, []).await;

    let touched = fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await;

    assert_eq!(
        (
            touched,
            uids_on(&fixture, fullscreen).await,
            uids_on(&fixture, combined).await,
            uids_on(&fixture, empty).await,
        ),
        (Ok(0), Some(vec![other]), Some(vec![other]), Some(vec![])),
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn scenes_with_widget_counts_scenes_not_instances() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    put_scene(
        &fixture,
        scene::SceneKind::Combined,
        [fixture.widget_uid, fixture.widget_uid],
    )
    .await;
    put_scene(&fixture, scene::SceneKind::Fullscreen, [fixture.widget_uid]).await;
    put_scene(&fixture, scene::SceneKind::Combined, [Uuid::new_v4()]).await;

    let count = fixture.service.scenes_with_widget(fixture.widget_uid).await;

    assert_eq!(count, 2);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn the_widget_name_is_its_manifest_name() {
    let (_temp, fixture) = fixture().await;

    let known = fixture.service.widget_name(fixture.widget_uid);
    let unknown = fixture.service.widget_name(Uuid::new_v4());

    assert_eq!((known, unknown), (Some("T".to_owned()), None));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_previewed_scene_keeps_the_widget() {
    let (_temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let scene_id = put_scene(&fixture, scene::SceneKind::Fullscreen, [fixture.widget_uid]).await;
    *fixture.service.preview_scene_id.lock().await = Some(scene_id);

    let touched = fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await;

    assert_eq!(
        (touched, uids_on(&fixture, scene_id).await),
        (
            Err(crate::web::SceneEditError::Busy),
            Some(vec![fixture.widget_uid])
        ),
        "the web app is editing the scene"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_save_keeps_the_scenes_as_they_were() {
    let (temp, fixture) = fixture().await;
    drop_fixture_scene(&fixture).await;
    let other = Uuid::new_v4();
    let fullscreen = put_scene(&fixture, scene::SceneKind::Fullscreen, [fixture.widget_uid]).await;
    let combined = put_scene(
        &fixture,
        scene::SceneKind::Combined,
        [fixture.widget_uid, other],
    )
    .await;
    let config_path = temp.path().join("bmc-config.json");
    let _ = std::fs::remove_file(&config_path);
    std::fs::create_dir_all(config_path.join("in-the-way"))
        .expect("BUG: a directory where the config goes fails the save");

    let touched = fixture
        .service
        .remove_widget_everywhere(fixture.widget_uid)
        .await;

    assert_eq!(
        (
            touched,
            uids_on(&fixture, fullscreen).await,
            uids_on(&fixture, combined).await,
        ),
        (
            Err(crate::web::SceneEditError::SaveFailed),
            Some(vec![fixture.widget_uid]),
            Some(vec![fixture.widget_uid, other]),
        ),
        "what runs must match what the device would load after a restart"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}
