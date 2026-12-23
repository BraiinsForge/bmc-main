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

mod edits;
mod kind;
mod layout;
mod platform;

use std::sync::Arc;

use bmc_widget_manifest::{ParamDefinition, ParamKey};
use tokio::sync::RwLock;

use super::SceneController;
use crate::compositor::testing::RecordingCompositor;
use crate::compositor::{DisplayInfo, DisplayShape, HardwareCapabilities, SlotGrid};
use crate::config::ConfigHandle;
use crate::scene;
use crate::secret_store::SecretStoreHandle;
use crate::test_support::manifest::{
    exact_viewport, param_key, string_param, widget_manifest, write_manifest,
};
use crate::widget::Coordinator;

pub(crate) const WIDGET_VERSION: semver::Version = semver::Version::new(1, 0, 0);

/// A controller over one installed widget, taking a small slot and the whole screen,
/// and a config holding one empty combined scene.
pub(crate) struct Fixture {
    pub(crate) scenes: Arc<SceneController>,
    pub(crate) coordinator: Arc<Coordinator>,
    pub(crate) compositor: Arc<RecordingCompositor>,
    pub(crate) config: Arc<RwLock<ConfigHandle>>,
    pub(crate) widget_uid: uuid::Uuid,
    pub(crate) scene_id: scene::SceneId,
    pub(crate) uploads_dir: std::path::PathBuf,
}

/// A real package with a sleeping binary, since an added widget is spawned
/// and the coordinator keeps retrying a binary that does not exist.
fn write_package(
    package: &std::path::Path,
    params: impl IntoIterator<Item = (ParamKey, ParamDefinition)>,
) -> uuid::Uuid {
    std::fs::create_dir(package).expect("BUG: create widget package");
    let widget_uid = uuid::Uuid::new_v4();
    let mut manifest = widget_manifest(widget_uid, WIDGET_VERSION, 317, 238);
    manifest.supported_viewports.push(exact_viewport(1280, 480));
    manifest
        .params
        .insert(param_key("label"), string_param("old"));
    manifest.params.extend(params);
    write_manifest(package, &manifest);
    crate::test_support::write_executable(
        &package.join("widget"),
        crate::test_support::SLEEPING_WIDGET,
    );
    widget_uid
}

/// The Deck's capabilities with `grid` as its slot grid.
pub(crate) fn deck_caps(grid: Option<SlotGrid>) -> HardwareCapabilities {
    HardwareCapabilities {
        display: DisplayInfo {
            width: 1_280,
            height: 480,
            shape: DisplayShape::Rectangular,
            dpi: 1,
        },
        slot_grid: grid,
        ..bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100).capabilities()
    }
}

/// Each test ends with `shutdown_widget_manager` to reap the package's widget.
pub(crate) async fn fixture() -> (tempfile::TempDir, Fixture) {
    fixture_with([]).await
}

/// [`fixture`] with `params` declared beside `label`.
pub(crate) async fn fixture_with(
    params: impl IntoIterator<Item = (ParamKey, ParamDefinition)>,
) -> (tempfile::TempDir, Fixture) {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let widget_uid = write_package(&temp.path().join("widget-package"), params);
    let uploads_dir = temp.path().join("uploads");
    std::fs::create_dir(&uploads_dir).expect("BUG: create the uploads dir");
    let secrets_dir = temp.path().join("secrets");
    std::fs::create_dir(&secrets_dir).expect("BUG: create the secrets dir");

    let config = Arc::new(RwLock::new(
        ConfigHandle::init(
            temp.path().join("bmc-config.json"),
            crate::config::ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await
        .0,
    ));
    let secret_store = Arc::new(RwLock::new(
        SecretStoreHandle::init(&secrets_dir.join("config.json")).await,
    ));
    let widget_manager =
        crate::widget::WidgetManager::init(vec![temp.path().to_path_buf()], false).await;
    let registry = widget_manager.registry();
    let upload_store = Arc::new(crate::uploads::UploadStore::new(
        uploads_dir.clone(),
        crate::uploads::UPLOADS_BUDGET_BYTES,
    ));
    let compositor = Arc::new(RecordingCompositor::default());
    let capabilities = deck_caps(Some(SlotGrid {
        columns: 4,
        rows: 2,
    }));
    let coordinator = Arc::new(Coordinator::new(
        widget_manager,
        Arc::clone(&compositor) as Arc<dyn crate::compositor::Compositor>,
        Some("test-display".to_owned()),
        Arc::clone(&registry),
        capabilities,
        Arc::clone(&secret_store),
        Arc::clone(&upload_store),
    ));
    let scenes = Arc::new(SceneController::new(
        registry,
        Arc::clone(&config),
        secret_store,
        Arc::clone(&coordinator),
        capabilities,
        upload_store,
    ));

    let scene = scene::Scene::combined();
    let scene_id = scene.id;
    config.write().await.scenes_mut().insert(scene_id, scene);
    (
        temp,
        Fixture {
            scenes,
            coordinator,
            compositor,
            config,
            widget_uid,
            scene_id,
            uploads_dir,
        },
    )
}

/// Turns every later save of the fixture's config into a failure.
pub(crate) fn block_saves(temp: &tempfile::TempDir) {
    let config_path = temp.path().join("bmc-config.json");
    let _ = std::fs::remove_file(&config_path);
    std::fs::create_dir_all(config_path.join("in-the-way"))
        .expect("BUG: a directory where the config goes fails the save");
}
