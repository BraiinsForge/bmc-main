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

//! Saving a scene's whole layout.

use super::{Fixture, block_saves, fixture};
use crate::scene::{SceneId, SceneKind, WidgetId, WidgetPlacement, WidgetPosition, WidgetSize};
use crate::scene_controller::{LayoutTarget, LayoutWidget, SceneError, revision};

/// A widget of the fixture's type the scene does not hold yet.
fn new_widget(fixture: &Fixture, size: WidgetSize, row: u8, col: u8) -> LayoutWidget {
    LayoutWidget {
        id: None,
        widget_type: fixture.widget_uid,
        size,
        position: WidgetPosition { row, col },
    }
}

/// `widget` as the scene already holds it, laid out anew.
fn kept(id: WidgetId, widget: LayoutWidget) -> LayoutWidget {
    LayoutWidget {
        id: Some(id),
        ..widget
    }
}

/// The scene's widgets: id, size, row and column.
async fn laid_out(fixture: &Fixture, scene: SceneId) -> Vec<(WidgetId, WidgetSize, u8, u8)> {
    fixture.config.read().await.scenes()[&scene]
        .widgets
        .values()
        .map(|widget| {
            let size = WidgetSize::try_from(&widget.placement).expect("BUG: a named size");
            (widget.id, size, widget.position.row, widget.position.col)
        })
        .collect()
}

/// The scene as a save drafted from it now names it.
async fn existing(fixture: &Fixture, id: SceneId) -> LayoutTarget {
    let revision = revision(&fixture.config.read().await.scenes()[&id]);
    LayoutTarget::Existing { id, revision }
}

async fn save(
    fixture: &Fixture,
    target: LayoutTarget,
    widgets: Vec<LayoutWidget>,
) -> Result<SceneId, SceneError> {
    fixture.scenes.save_layout(target, widgets).await
}

#[tokio::test(start_paused = true)]
async fn a_scene_whose_save_failed_is_not_kept() {
    let (temp, fixture) = fixture().await;
    let scenes_before: Vec<_> = fixture
        .config
        .read()
        .await
        .scenes()
        .keys()
        .copied()
        .collect();
    block_saves(&temp);

    let refused = save(
        &fixture,
        LayoutTarget::New,
        vec![new_widget(&fixture, WidgetSize::Small, 0, 0)],
    )
    .await;

    let scenes_after: Vec<_> = fixture
        .config
        .read()
        .await
        .scenes()
        .keys()
        .copied()
        .collect();
    assert_eq!(
        (refused, scenes_after),
        (Err(SceneError::SaveFailed), scenes_before),
        "what runs must match what the device would load after a restart"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_new_combined_scene_holds_the_widgets_saved() {
    let (_temp, fixture) = fixture().await;

    let saved = save(
        &fixture,
        LayoutTarget::New,
        vec![
            new_widget(&fixture, WidgetSize::Small, 1, 3),
            new_widget(&fixture, WidgetSize::Small, 0, 0),
        ],
    )
    .await
    .expect("BUG: two small widgets fit an empty grid");

    let placed: Vec<_> = laid_out(&fixture, saved)
        .await
        .into_iter()
        .map(|(_, size, row, col)| (size, row, col))
        .collect();
    assert_eq!(
        placed,
        [(WidgetSize::Small, 1, 3), (WidgetSize::Small, 0, 0)]
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn an_empty_new_scene_is_kept_switched_on_and_last() {
    let (_temp, fixture) = fixture().await;

    let saved = save(&fixture, LayoutTarget::New, Vec::new())
        .await
        .expect("BUG: a combined scene may be empty");

    let config = fixture.config.read().await;
    let (last_id, last) = config.scenes().last().expect("BUG: the device has scenes");
    assert_eq!(
        (*last_id, last.enabled, last.widgets.len()),
        (saved, true, 0)
    );
    drop(config);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_layout_is_full_screen_while_a_widget_fills_it() {
    let (_temp, fixture) = fixture().await;
    let scene = save(
        &fixture,
        LayoutTarget::New,
        vec![new_widget(&fixture, WidgetSize::Small, 0, 0)],
    )
    .await
    .expect("BUG: a small widget fits an empty grid");
    let (id, ..) = laid_out(&fixture, scene).await[0];

    let mut kinds = Vec::new();
    let mut widgets = Vec::new();
    for size in [WidgetSize::Full, WidgetSize::Small] {
        let target = existing(&fixture, scene).await;
        save(
            &fixture,
            target,
            vec![kept(id, new_widget(&fixture, size, 0, 0))],
        )
        .await
        .expect("BUG: the widget supports both sizes");
        kinds.push(fixture.config.read().await.scenes()[&scene].kind.clone());
        widgets.extend(laid_out(&fixture, scene).await);
    }

    assert_eq!(
        (kinds, widgets),
        (
            vec![SceneKind::Fullscreen, SceneKind::Combined],
            vec![(id, WidgetSize::Full, 0, 0), (id, WidgetSize::Small, 0, 0)]
        ),
        "the widget stays the same one through both sizes"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_save_drops_the_widgets_it_leaves_out_and_moves_the_ones_it_keeps() {
    let (_temp, fixture) = fixture().await;
    let scene = save(
        &fixture,
        LayoutTarget::New,
        vec![
            new_widget(&fixture, WidgetSize::Small, 0, 0),
            new_widget(&fixture, WidgetSize::Small, 0, 1),
        ],
    )
    .await
    .expect("BUG: two small widgets fit an empty grid");
    let (first, ..) = laid_out(&fixture, scene).await[0];
    let target = existing(&fixture, scene).await;

    save(
        &fixture,
        target,
        vec![kept(first, new_widget(&fixture, WidgetSize::Small, 1, 2))],
    )
    .await
    .expect("BUG: a widget moves to a free slot");

    assert_eq!(
        laid_out(&fixture, scene).await,
        [(first, WidgetSize::Small, 1, 2)]
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_refused_save_leaves_the_scene_as_it_was() {
    let (_temp, fixture) = fixture().await;
    let scene = save(
        &fixture,
        LayoutTarget::New,
        vec![new_widget(&fixture, WidgetSize::Small, 0, 0)],
    )
    .await
    .expect("BUG: a small widget fits an empty grid");
    let before = laid_out(&fixture, scene).await;
    let target = existing(&fixture, scene).await;
    let mut saves = fixture.config.read().await.subscribe_scenes_change();

    let refused = save(
        &fixture,
        target,
        vec![
            kept(before[0].0, new_widget(&fixture, WidgetSize::Small, 1, 1)),
            new_widget(&fixture, WidgetSize::Small, 1, 1),
        ],
    )
    .await;

    assert_eq!(
        (
            refused,
            laid_out(&fixture, scene).await,
            saves.try_recv().is_err()
        ),
        (Err(SceneError::Occupied), before, true),
        "a save is kept whole or not at all"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_new_scene_and_its_widgets_are_saved_at_once() {
    let (_temp, fixture) = fixture().await;
    let mut saves = fixture.config.read().await.subscribe_scenes_change();

    save(
        &fixture,
        LayoutTarget::New,
        vec![
            new_widget(&fixture, WidgetSize::Small, 0, 0),
            new_widget(&fixture, WidgetSize::Small, 0, 1),
        ],
    )
    .await
    .expect("BUG: two small widgets fit an empty grid");

    let mut count = 0;
    while saves.try_recv().is_ok() {
        count += 1;
    }
    assert_eq!(
        count, 1,
        "a scene saved a widget at a time would show half done"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_layout_drafted_before_another_edit_is_refused() {
    let (_temp, fixture) = fixture().await;
    let scene = save(
        &fixture,
        LayoutTarget::New,
        vec![new_widget(&fixture, WidgetSize::Small, 0, 0)],
    )
    .await
    .expect("BUG: a small widget fits an empty grid");
    let drafted = existing(&fixture, scene).await;
    let (moved, ..) = laid_out(&fixture, scene).await[0];
    fixture
        .config
        .write()
        .await
        .scenes_mut()
        .get_mut(&scene)
        .expect("BUG: the scene was saved")
        .widgets
        .get_mut(&moved)
        .expect("BUG: the widget was saved")
        .position = WidgetPosition { row: 1, col: 1 };

    let refused = save(&fixture, drafted, Vec::new()).await;

    assert_eq!(
        (refused, laid_out(&fixture, scene).await),
        (
            Err(SceneError::Conflict),
            vec![(moved, WidgetSize::Small, 1, 1)]
        ),
        "the edit made meanwhile stays"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_settings_change_meanwhile_does_not_refuse_a_layout() {
    let (_temp, fixture) = fixture().await;
    let scene = save(
        &fixture,
        LayoutTarget::New,
        vec![new_widget(&fixture, WidgetSize::Small, 0, 0)],
    )
    .await
    .expect("BUG: a small widget fits an empty grid");
    let drafted = existing(&fixture, scene).await;
    let (id, ..) = laid_out(&fixture, scene).await[0];
    fixture
        .config
        .write()
        .await
        .scenes_mut()
        .get_mut(&scene)
        .expect("BUG: the scene was saved")
        .enabled = false;

    let saved = save(
        &fixture,
        drafted,
        vec![kept(id, new_widget(&fixture, WidgetSize::Small, 1, 0))],
    )
    .await;

    assert_eq!(
        saved,
        Ok(scene),
        "a layout replaces only the widgets and their places"
    );
    fixture.coordinator.shutdown_widget_manager().await;
}

#[tokio::test(start_paused = true)]
async fn a_widget_named_twice_is_refused() {
    let (_temp, fixture) = fixture().await;
    let scene = save(
        &fixture,
        LayoutTarget::New,
        vec![new_widget(&fixture, WidgetSize::Small, 0, 0)],
    )
    .await
    .expect("BUG: a small widget fits an empty grid");
    let (id, ..) = laid_out(&fixture, scene).await[0];
    let target = existing(&fixture, scene).await;

    let refused = save(
        &fixture,
        target,
        vec![
            kept(id, new_widget(&fixture, WidgetSize::Small, 0, 0)),
            kept(id, new_widget(&fixture, WidgetSize::Small, 1, 3)),
        ],
    )
    .await;

    assert_eq!(refused, Err(SceneError::WidgetTwice(id)));
    fixture.coordinator.shutdown_widget_manager().await;
}

#[test]
fn the_revision_follows_the_layout() {
    let mut scene =
        crate::scene::Scene::fullscreen(uuid::Uuid::new_v4(), std::collections::BTreeMap::new());
    let before = revision(&scene);
    let widget = scene
        .widgets
        .values_mut()
        .next()
        .expect("BUG: a full screen scene holds a widget");
    widget.placement = WidgetPlacement::from(WidgetSize::Large);

    assert_ne!(revision(&scene), before);
}
