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

//! A full screen scene keeps its widget where it is, at full size.

use std::collections::BTreeMap;

use super::{Fixture, fixture};
use crate::scene::{Scene, SceneId, WidgetId, WidgetPlacement, WidgetPosition, WidgetSize};
use crate::scene_controller::{SceneError, WidgetEdit, WidgetSettings};

const ORIGIN: WidgetPosition = WidgetPosition { row: 0, col: 0 };

fn edit(position: WidgetPosition, size: WidgetSize) -> WidgetEdit {
    WidgetEdit {
        position,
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

#[tokio::test(start_paused = true)]
async fn a_full_screen_scene_keeps_its_widget() {
    let (_temp, fixture) = fixture().await;
    let (scene, widget) = full_screen(&fixture).await;

    let refused = fixture.scenes.remove_widget(scene, widget).await;

    assert_eq!(refused, Err(SceneError::FullScreenWidgetRemoved));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_full_screen_widget_is_not_resized() {
    let (_temp, fixture) = fixture().await;
    let (scene, widget) = full_screen(&fixture).await;

    let refused = fixture
        .scenes
        .update_widget(scene, widget, edit(ORIGIN, WidgetSize::Small))
        .await;

    assert_eq!(refused.err(), Some(SceneError::FullScreenWidgetResized));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_full_screen_widget_is_not_moved() {
    let (_temp, fixture) = fixture().await;
    let (scene, widget) = full_screen(&fixture).await;

    let refused = fixture
        .scenes
        .update_widget(
            scene,
            widget,
            edit(WidgetPosition { row: 1, col: 0 }, WidgetSize::Full),
        )
        .await;

    assert_eq!(refused.err(), Some(SceneError::FullScreenWidgetMoved));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_full_screen_widget_may_stay_as_it_is() {
    let (_temp, fixture) = fixture().await;
    let (scene, widget) = full_screen(&fixture).await;

    let updated = fixture
        .scenes
        .update_widget(scene, widget, edit(ORIGIN, WidgetSize::Full))
        .await;

    assert!(matches!(updated, Ok(None)), "kept as it was: {updated:?}");
    fixture.coordinator.shutdown_widget_manager().await;
}
