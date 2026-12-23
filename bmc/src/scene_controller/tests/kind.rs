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

//! A scene's kind follows its widgets, whichever edit changed them.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Fixture, deck_caps, fixture};
use crate::scene::{
    Scene, SceneId, SceneKind, WidgetId, WidgetPlacement, WidgetPosition, WidgetSize,
};
use crate::scene_controller::{SceneError, WidgetEdit, WidgetSettings};

const ORIGIN: WidgetPosition = WidgetPosition { row: 0, col: 0 };

fn edit(size: WidgetSize) -> WidgetEdit {
    WidgetEdit {
        position: ORIGIN,
        placement: WidgetPlacement::from(size),
        settings: WidgetSettings::default(),
    }
}

/// A full screen scene of the fixture's widget, beside the fixture's own scene.
async fn full_screen(fixture: &Fixture) -> (SceneId, WidgetId) {
    let scene = Scene::fullscreen(fixture.widget_uid, BTreeMap::new());
    let ids = (
        scene.id,
        *scene
            .widgets
            .keys()
            .next()
            .expect("BUG: a full screen scene has its widget"),
    );
    fixture
        .config
        .write()
        .await
        .scenes_mut()
        .insert(scene.id, scene);
    ids
}

async fn kind_and_widgets(fixture: &Fixture, id: SceneId) -> (SceneKind, usize) {
    let config = fixture.config.read().await;
    let scene = &config.scenes()[&id];
    (scene.kind.clone(), scene.widgets.len())
}

#[tokio::test(start_paused = true)]
async fn a_full_size_widget_makes_an_empty_scene_full_screen() {
    let (_temp, fixture) = fixture().await;

    fixture
        .scenes
        .add_widget(fixture.scene_id, fixture.widget_uid, edit(WidgetSize::Full))
        .await
        .expect("BUG: a full size widget fits an empty scene");

    assert_eq!(
        kind_and_widgets(&fixture, fixture.scene_id).await,
        (SceneKind::Fullscreen, 1)
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn shrinking_a_full_screen_widget_makes_its_scene_combined() {
    let (_temp, fixture) = fixture().await;
    let (scene, widget) = full_screen(&fixture).await;

    fixture
        .scenes
        .update_widget(scene, widget, edit(WidgetSize::Small))
        .await
        .expect("BUG: the widget draws at the small size");

    assert_eq!(
        kind_and_widgets(&fixture, scene).await,
        (SceneKind::Combined, 1)
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn removing_a_full_screen_widget_leaves_an_empty_combined_scene() {
    let (_temp, fixture) = fixture().await;
    let (scene, widget) = full_screen(&fixture).await;

    fixture
        .scenes
        .remove_widget(scene, widget)
        .await
        .expect("BUG: a scene's widget may be removed");

    assert_eq!(
        kind_and_widgets(&fixture, scene).await,
        (SceneKind::Combined, 0)
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn without_a_slot_grid_a_full_screen_scene_keeps_its_widget() {
    let (_temp, mut fixture) = fixture().await;
    Arc::get_mut(&mut fixture.scenes)
        .expect("BUG: the fixture holds the only controller")
        .set_capabilities(deck_caps(None));
    let (scene, widget) = full_screen(&fixture).await;

    let refused = fixture.scenes.remove_widget(scene, widget).await;

    assert_eq!(
        (refused, kind_and_widgets(&fixture, scene).await),
        (Err(SceneError::NoSlotGrid), (SceneKind::Fullscreen, 1))
    );
    fixture.coordinator.shutdown_widget_manager().await;
}
