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

//! The stamp follows the params: set by every add, moved by an update
//! only when the values change.

use std::sync::Arc;

use tokio::sync::RwLock;

use super::{add_fullscreen_scene, add_widget, fields_one, string_value, update_widget};
use crate::config::ConfigHandle;
use crate::scene;
use crate::web::grpc::scene_management::SceneManagementService;
use crate::widget::Coordinator;
use bmc_grpc::web;
use bmc_widget_manifest::{ParamDefinition, ParamKey};

const WIDGET_VERSION: semver::Version = crate::scene_controller::tests::WIDGET_VERSION;

pub(super) struct Fixture {
    pub(super) service: SceneManagementService,
    pub(super) coordinator: Arc<Coordinator>,
    pub(super) config: Arc<RwLock<ConfigHandle>>,
    pub(super) widget_uid: uuid::Uuid,
    pub(super) scene_id: scene::SceneId,
    pub(super) uploads_dir: std::path::PathBuf,
}

/// Each test ends with `shutdown_widget_manager` to reap the package's widget.
pub(super) async fn fixture() -> (tempfile::TempDir, Fixture) {
    fixture_with([]).await
}

/// The scene controller's fixture, with `params` declared beside `label`, served to the web app.
pub(super) async fn fixture_with(
    params: impl IntoIterator<Item = (ParamKey, ParamDefinition)>,
) -> (tempfile::TempDir, Fixture) {
    let (temp, scenes) = crate::scene_controller::tests::fixture_with(params).await;
    let (led_tx, _led_rx) = tokio::sync::mpsc::channel(16);
    let led_coordinator = crate::led_coordinator::spawn_led_coordinator(led_tx);
    (
        temp,
        Fixture {
            service: SceneManagementService::new(scenes.scenes, led_coordinator),
            coordinator: scenes.coordinator,
            config: scenes.config,
            widget_uid: scenes.widget_uid,
            scene_id: scenes.scene_id,
            uploads_dir: scenes.uploads_dir,
        },
    )
}

pub(super) fn widget_config(widget_uid: uuid::Uuid, label: &str) -> web::WidgetConfig {
    web::WidgetConfig {
        widget_uid: widget_uid.to_string(),
        params: fields_one("label", string_value(label)).into(),
        credential_bindings: web::CredentialBindings::default().into(),
    }
}

async fn stored_widget(fixture: &Fixture, scene_id: scene::SceneId) -> scene::Widget {
    fixture.config.read().await.scenes()[&scene_id]
        .widgets
        .values()
        .next()
        .expect("BUG: one widget in the scene")
        .clone()
}

pub(super) async fn add_small_widget(fixture: &Fixture, label: &str) -> scene::Widget {
    add_widget(
        &fixture.service,
        web::AddWidgetRequest {
            scene_id: fixture.scene_id.to_string(),
            position: web::WidgetPosition::default().into(),
            size: web::WidgetSize::Small.into(),
            config: widget_config(fixture.widget_uid, label).into(),
        },
    )
    .await
    .expect("BUG: add a valid widget");
    stored_widget(fixture, fixture.scene_id).await
}

pub(super) fn update_request(
    fixture: &Fixture,
    widget: &scene::Widget,
    label: &str,
) -> web::UpdateWidgetRequest {
    web::UpdateWidgetRequest {
        scene_id: fixture.scene_id.to_string(),
        id: widget.id.to_string(),
        position: web::WidgetPosition::default().into(),
        size: web::WidgetSize::Small.into(),
        params: fields_one("label", string_value(label)).into(),
        credential_bindings: web::CredentialBindings::default().into(),
    }
}

async fn set_stamp(fixture: &Fixture, widget_id: scene::WidgetId, stamp: Option<semver::Version>) {
    let mut config = fixture.config.write().await;
    let scene = config
        .scenes_mut()
        .get_mut(&fixture.scene_id)
        .expect("BUG: fixture scene");
    scene
        .widgets
        .get_mut(&widget_id)
        .expect("BUG: fixture widget")
        .params_version = stamp;
}

#[tokio::test]
async fn add_widget_stamps_the_installed_version() {
    let (_temp, fixture) = fixture().await;
    let widget = add_small_widget(&fixture, "new").await;
    assert_eq!(
        widget.params_version,
        Some(WIDGET_VERSION),
        "params added on the installed manifest have its shape, so no gate may migrate them"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn add_fullscreen_scene_stamps_the_installed_version() {
    let (_temp, fixture) = fixture().await;
    let scene_id = add_fullscreen_scene(
        &fixture.service,
        web::AddFullscreenSceneRequest {
            config: widget_config(fixture.widget_uid, "new").into(),
        },
    )
    .await
    .expect("BUG: add a valid fullscreen scene")
    .body
    .value;
    let scene_id: scene::SceneId = scene_id
        .parse::<uuid::Uuid>()
        .expect("BUG: scene id")
        .into();
    let widget = stored_widget(&fixture, scene_id).await;
    assert_eq!(
        widget.params_version,
        Some(WIDGET_VERSION),
        "a fullscreen scene adds its widget on the installed manifest, like an add"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn update_with_changed_values_moves_the_stamp() {
    let (_temp, fixture) = fixture().await;
    let widget = add_small_widget(&fixture, "old").await;
    set_stamp(&fixture, widget.id, None).await;

    update_widget(&fixture.service, update_request(&fixture, &widget, "new"))
        .await
        .expect("BUG: valid update");

    let stored = stored_widget(&fixture, fixture.scene_id).await;
    assert_eq!(
        stored.params_version,
        Some(WIDGET_VERSION),
        "changed values were validated against the installed manifest, so they have its shape"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn update_with_equal_values_keeps_the_stamp() {
    let (_temp, fixture) = fixture().await;
    let widget = add_small_widget(&fixture, "old").await;
    let older = semver::Version::new(0, 9, 0);
    set_stamp(&fixture, widget.id, Some(older.clone())).await;

    update_widget(&fixture.service, update_request(&fixture, &widget, "old"))
        .await
        .expect("BUG: valid no-op update");

    let stored = stored_widget(&fixture, fixture.scene_id).await;
    assert_eq!(
        stored.params_version,
        Some(older),
        "a save that changes no value must neither clear the stamp nor claim the current shape"
    );
    assert_eq!(stored.params, widget.params);
    fixture.coordinator.shutdown_widget_manager().await;
}
