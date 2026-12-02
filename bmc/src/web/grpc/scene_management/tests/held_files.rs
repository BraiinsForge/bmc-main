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

//! A save refuses a picture the device no longer holds, unless the saved settings already name it.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::params_version::{Fixture, fixture_with};
use super::{
    add_fullscreen_scene, add_widget, clone_scene, list_value, string_value, update_widget,
};
use crate::scene;
use crate::test_support::manifest::{file_list_param, optional_file_param, param_key};
use crate::uploads::{UPLOADS_BUDGET_BYTES, UploadCollector, UploadStore};
use crate::web::grpc::tests::field_violations;
use bmc_grpc::web;

const HELD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const UNHELD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const REPLACEMENT: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

async fn fixture_with_file_param() -> (tempfile::TempDir, Fixture) {
    let (temp, fixture) = fixture_with([(param_key("photo"), optional_file_param())]).await;
    std::fs::write(fixture.uploads_dir.join(HELD), b"jpeg").expect("BUG: hold the picture");
    (temp, fixture)
}

fn params(photo: &str) -> web::FieldValues {
    web::FieldValues {
        fields: [
            ("label".to_owned(), string_value("old")),
            ("photo".to_owned(), string_value(photo)),
        ]
        .into_iter()
        .collect(),
    }
}

fn widget_config(fixture: &Fixture, params: web::FieldValues) -> web::WidgetConfig {
    web::WidgetConfig {
        widget_uid: fixture.widget_uid.to_string(),
        params: params.into(),
        credential_bindings: web::CredentialBindings::default().into(),
    }
}

async fn add_small_widget(
    fixture: &Fixture,
    params: web::FieldValues,
) -> Result<(), connectrpc::ConnectError> {
    add_widget(
        &fixture.service,
        web::AddWidgetRequest {
            scene_id: fixture.scene_id.to_string(),
            position: web::WidgetPosition::default().into(),
            size: web::WidgetSize::Small.into(),
            config: widget_config(fixture, params).into(),
        },
    )
    .await
    .map(drop)
}

fn refused_fields(error: &connectrpc::ConnectError) -> Vec<String> {
    field_violations(error)
        .into_iter()
        .map(|violation| violation.field)
        .collect()
}

async fn only_widget(fixture: &Fixture) -> scene::Widget {
    fixture.config.read().await.scenes()[&fixture.scene_id]
        .widgets
        .values()
        .next()
        .expect("BUG: one widget in the scene")
        .clone()
}

async fn update_photo(
    fixture: &Fixture,
    widget: &scene::Widget,
    photo: &str,
) -> Result<(), connectrpc::ConnectError> {
    update_widget(
        &fixture.service,
        web::UpdateWidgetRequest {
            scene_id: fixture.scene_id.to_string(),
            id: widget.id.to_string(),
            position: web::WidgetPosition::default().into(),
            size: web::WidgetSize::Small.into(),
            params: params(photo).into(),
            credential_bindings: web::CredentialBindings::default().into(),
        },
    )
    .await
    .map(drop)
}

#[tokio::test]
async fn a_widget_naming_a_picture_the_device_lacks_is_not_added() {
    let (_temp, fixture) = fixture_with_file_param().await;

    let error = add_small_widget(&fixture, params(UNHELD))
        .await
        .expect_err("an unknown picture must not reach the config");

    assert_eq!(refused_fields(&error), [r#"params["photo"]"#]);
    assert!(
        fixture.config.read().await.scenes()[&fixture.scene_id]
            .widgets
            .is_empty()
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn an_update_to_a_picture_the_device_lacks_keeps_the_stored_params() {
    let (_temp, fixture) = fixture_with_file_param().await;
    add_small_widget(&fixture, params(HELD))
        .await
        .expect("BUG: a held picture is saved");
    let before = only_widget(&fixture).await;

    let error = update_photo(&fixture, &before, UNHELD)
        .await
        .expect_err("an unknown picture must not reach the config");

    assert_eq!(refused_fields(&error), [r#"params["photo"]"#]);
    assert_eq!(only_widget(&fixture).await.params, before.params);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn a_fullscreen_scene_naming_a_picture_the_device_lacks_is_not_added() {
    let (_temp, fixture) = fixture_with_file_param().await;
    let scenes_before = fixture.config.read().await.scenes().len();

    let error = add_fullscreen_scene(
        &fixture.service,
        web::AddFullscreenSceneRequest {
            config: widget_config(&fixture, params(UNHELD)).into(),
        },
    )
    .await
    .expect_err("an unknown picture must not reach the config");

    assert_eq!(refused_fields(&error), [r#"params["photo"]"#]);
    assert_eq!(fixture.config.read().await.scenes().len(), scenes_before);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn a_widget_whose_saved_picture_was_lost_can_still_be_saved_unchanged() {
    let (_temp, fixture) = fixture_with_file_param().await;
    add_small_widget(&fixture, params(HELD))
        .await
        .expect("BUG: a held picture is saved");
    std::fs::remove_file(fixture.uploads_dir.join(HELD)).expect("BUG: delete the picture");
    let before = only_widget(&fixture).await;

    update_photo(&fixture, &before, HELD).await.expect(
        "a picture the config already names is never swept, so a data partition reset must not pin the widget in place",
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn a_scene_whose_picture_was_lost_still_clones() {
    let (_temp, fixture) = fixture_with_file_param().await;
    add_small_widget(&fixture, params(HELD))
        .await
        .expect("BUG: a held picture is saved");
    std::fs::remove_file(fixture.uploads_dir.join(HELD)).expect("BUG: delete the picture");
    let scenes_before = fixture.config.read().await.scenes().len();

    clone_scene(&fixture.service, &fixture.scene_id.to_string())
        .await
        .expect(
            "a clone names only pictures its source scene already names, which the sweep keeps",
        );

    assert_eq!(
        fixture.config.read().await.scenes().len(),
        scenes_before + 1
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn a_lost_picture_in_a_list_is_refused_at_its_own_row() {
    let (_temp, fixture) = fixture_with([(param_key("photos"), file_list_param())]).await;
    std::fs::write(fixture.uploads_dir.join(HELD), b"jpeg").expect("BUG: hold the picture");
    let photos = web::FieldValues {
        fields: [
            ("label".to_owned(), string_value("old")),
            (
                "photos".to_owned(),
                list_value(vec![string_value(HELD), string_value(UNHELD)]),
            ),
        ]
        .into_iter()
        .collect(),
    };

    let error = add_small_widget(&fixture, photos)
        .await
        .expect_err("an unknown picture must not reach the config");

    assert_eq!(
        refused_fields(&error),
        [r#"params["photos"][1]"#],
        "the user must see which of the pictures to upload again"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test]
async fn cancelling_a_dialog_restores_an_old_picture_its_preview_replaced() {
    let (_temp, fixture) = fixture_with_file_param().await;
    add_small_widget(&fixture, params(HELD))
        .await
        .expect("BUG: a held picture is saved");
    std::fs::File::options()
        .write(true)
        .open(fixture.uploads_dir.join(HELD))
        .and_then(|file| file.set_modified(SystemTime::now() - Duration::from_hours(24 * 7)))
        .expect("BUG: age the saved picture");
    std::fs::write(fixture.uploads_dir.join(REPLACEMENT), b"jpeg")
        .expect("BUG: hold the replacement");
    let widget = only_widget(&fixture).await;
    update_photo(&fixture, &widget, REPLACEMENT)
        .await
        .expect("BUG: the preview saves the replacement");

    UploadCollector::new(
        Arc::new(UploadStore::new(
            fixture.uploads_dir.clone(),
            UPLOADS_BUDGET_BYTES,
        )),
        Arc::clone(&fixture.config),
    )
    .sweep_now()
    .await;

    update_photo(&fixture, &widget, HELD)
        .await
        .expect("Cancel restores the picture the preview replaced, however old its upload");
    fixture.coordinator.shutdown_widget_manager().await;
}
