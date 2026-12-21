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

use super::params_version::fixture;
use crate::scene;
use crate::widget::install_confirm::Requester;
use bmc_widget_manifest::ParamValue;

#[tokio::test(start_paused = true)]
async fn a_placed_widget_shows_on_a_fullscreen_scene_with_its_defaults() {
    let (_temp, fixture) = fixture().await;

    let scene_id = fixture
        .service
        .place_installed_widget(fixture.widget_uid)
        .await
        .expect("BUG: the stamp widget fits the fullscreen viewport");

    let scene_id: scene::SceneId = scene_id
        .parse::<uuid::Uuid>()
        .expect("BUG: scene id")
        .into();
    let config = fixture.config.read().await;
    let scene = &config.scenes()[&scene_id];
    let tile = scene.widgets.values().next().expect("BUG: one tile");
    assert_eq!(
        (&scene.kind, tile.widget_type_id, tile.params.get("label")),
        (
            &scene::SceneKind::Fullscreen,
            fixture.widget_uid,
            Some(&ParamValue::String("old".into()))
        ),
    );
    drop(config);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_placed_widget_instance_asks_as_its_app() {
    let (_temp, fixture) = fixture().await;
    let scene_id = fixture
        .service
        .place_installed_widget(fixture.widget_uid)
        .await
        .expect("BUG: the stamp widget fits the fullscreen viewport");
    let scene_id: scene::SceneId = scene_id
        .parse::<uuid::Uuid>()
        .expect("BUG: scene id")
        .into();
    let instance_id = {
        let config = fixture.config.read().await;
        config.scenes()[&scene_id]
            .widgets
            .values()
            .next()
            .expect("BUG: one tile")
            .id
            .to_string()
    };

    let requester = fixture.service.requester(&instance_id).await;

    assert_eq!(
        requester,
        Some(Requester {
            uid: fixture.widget_uid,
            name: "T".to_owned()
        })
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn an_unknown_or_malformed_instance_has_no_requester() {
    let (_temp, fixture) = fixture().await;

    let unknown = fixture
        .service
        .requester(&uuid::Uuid::new_v4().to_string())
        .await;
    let malformed = fixture.service.requester("not-a-uuid").await;

    assert_eq!((unknown, malformed), (None, None));
    fixture.coordinator.shutdown_widget_manager().await;
}
