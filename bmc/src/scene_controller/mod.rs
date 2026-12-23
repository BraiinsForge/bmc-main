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

//! The scenes' rules, which every edit goes through, whichever client asks for it:
//! the web app over gRPC, or an overlay over `deck_scene_management_v1`.

mod layout;
mod platform;
mod settings;
mod widgets;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use bmc_field_schema::FileHash;
use bmc_platform::HardwareCapabilities;
use bmc_widget_manifest::{Manifest, ParamKey, ParamValue};
use indexmap::IndexMap;
use tokio::sync::{Mutex, Notify, RwLock, RwLockReadGuard, broadcast, watch};
use tokio::time;
use uuid::Uuid;

use crate::config::{ConfigHandle, MAX_RUNNING_WIDGETS, WidgetSceneMap, fits_running_widgets};
use crate::data::{Account, AccountId, SceneCycling};
use crate::scene::{Scene, SceneId, SceneKind, Widget, WidgetId, WidgetPlacement, WidgetSize};
use crate::secret_store::SecretStoreHandle;
use crate::uploads::UploadStore;
use crate::widget::{Coordinator, WidgetInfo, WidgetRegistry};

pub(crate) use layout::{LayoutTarget, LayoutWidget, revision};
#[cfg(test)]
pub(crate) use platform::bmc100_platform_descriptor;
pub(crate) use platform::{PlatformDescriptor, viewport_shape};
pub(crate) use settings::{CredentialRefusal, CredentialViolation, WidgetSettings, WidgetValues};
#[cfg(test)]
pub(crate) use settings::{credential_bindings, widget_params};
pub(crate) use widgets::WidgetEdit;

/// Why a scene edit did not happen.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub(crate) enum SceneError {
    #[error("scene {0} not found")]
    SceneNotFound(SceneId),
    #[error("widget {0} not found")]
    WidgetNotFound(WidgetId),
    #[error("the widget packages are reloading")]
    Reloading,
    #[error("the scene is being previewed")]
    Previewed,
    #[error("another scene is being previewed")]
    PreviewBusy,
    #[error("the device already runs {MAX_RUNNING_WIDGETS} widgets")]
    OverCapacity,
    #[error("the scenes could not be saved")]
    SaveFailed,
    #[error("a scene would show for less than {:?}", Scene::MIN_CYCLE_DURATION)]
    CycleTooShort,
    #[error("position {index} is past the end of {len} scenes")]
    PositionPastEnd { index: usize, len: usize },
    #[error("the scene changed since the layout saved over it was read")]
    Conflict,
    #[error("the display has no slot grid")]
    NoSlotGrid,
    #[error("widget {0} is not installed")]
    WidgetNotInstalled(Uuid),
    #[error("the display has no slots of this size")]
    SizeNotSupported,
    #[error("widget {0} does not draw at this size")]
    WidgetLacksSize(Uuid),
    #[error("the widget reaches past the grid")]
    OutOfBounds,
    #[error("another widget is in the slot")]
    Occupied,
    #[error("a full screen scene keeps its widget")]
    FullScreenWidgetRemoved,
    #[error("a full screen widget stays where it is")]
    FullScreenWidgetMoved,
    #[error("a full screen widget keeps its size")]
    FullScreenWidgetResized,
    #[error("widget {0} is laid out twice")]
    WidgetTwice(WidgetId),
    #[error("widget {0} is laid out as another type")]
    WidgetTypeChanged(WidgetId),
    #[error("widget {0} has a setting with no default")]
    DefaultsRefused(Uuid),
    #[error("a picture widget {0} shows by default is not on the device")]
    PictureMissing(Uuid),
    #[error("the widget's settings break its schema: {0:?}")]
    ParamsRefused(Vec<bmc_field_schema::Violation>),
    #[error("the widget's accounts cannot be bound: {0:?}")]
    CredentialsRefused(Vec<CredentialViolation>),
    #[error("pictures the settings name are no longer on the device: {0:?}")]
    PicturesGone(Vec<String>),
}

/// How long deleting a scene waits for a preview of it to end before refusing.
/// A client that closed its preview looks live until the server sees the stream drop.
pub(crate) const PREVIEW_RELEASE_WAIT: Duration = Duration::from_secs(2);

/// An installed widget, with the sizes it can be placed at on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstalledWidget {
    pub(crate) uid: Uuid,
    pub(crate) name: String,
    pub(crate) sizes: Vec<WidgetSize>,
}

/// Edits the scenes, keeping what runs and what the compositor shows in step with what is saved.
#[derive(Debug)]
pub(crate) struct SceneController {
    registry: Arc<WidgetRegistry>,
    config: Arc<RwLock<ConfigHandle>>,
    /// Lock order wherever both are held: `config` first, then this.
    secret_store: Arc<RwLock<SecretStoreHandle>>,
    coordinator: Arc<Coordinator>,
    capabilities: HardwareCapabilities,
    upload_store: Arc<UploadStore>,
    /// The scene a preview holds open, which the compositor shows alone while it lasts.
    ///
    /// **Lock order:** always acquire this mutex *before* `config`.
    /// Without it tokio's write-preferring `RwLock` can deadlock under a queued config writer.
    preview: Arc<Mutex<Option<SceneId>>>,
    /// Signalled once a [`PreviewHold`] has released `preview`.
    preview_released: Arc<Notify>,
}

impl SceneController {
    pub(crate) fn new(
        registry: Arc<WidgetRegistry>,
        config: Arc<RwLock<ConfigHandle>>,
        secret_store: Arc<RwLock<SecretStoreHandle>>,
        coordinator: Arc<Coordinator>,
        capabilities: HardwareCapabilities,
        upload_store: Arc<UploadStore>,
    ) -> Self {
        let preview = coordinator.preview_scene_state();
        Self {
            registry,
            config,
            secret_store,
            coordinator,
            capabilities,
            upload_store,
            preview,
            preview_released: Arc::new(Notify::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn registry(&self) -> &Arc<WidgetRegistry> {
        &self.registry
    }

    #[cfg(test)]
    pub(crate) fn coordinator(&self) -> &Arc<Coordinator> {
        &self.coordinator
    }

    #[cfg(test)]
    pub(crate) fn secret_store(&self) -> &Arc<RwLock<SecretStoreHandle>> {
        &self.secret_store
    }

    #[cfg(test)]
    pub(crate) fn set_capabilities(&mut self, capabilities: HardwareCapabilities) {
        self.capabilities = capabilities;
    }

    /// What the display offers a widget.
    pub(crate) fn platform(&self) -> PlatformDescriptor {
        PlatformDescriptor::from(&self.capabilities)
    }

    /// Every installed widget.
    pub(crate) fn widget_infos(&self) -> Vec<WidgetInfo> {
        self.registry.list()
    }

    /// Reads the scenes in cycling order, with the accounts their widgets are bound to
    /// and how many widgets run.
    pub(crate) async fn read_scenes<T>(
        &self,
        read: impl FnOnce(&IndexMap<SceneId, Scene>, &IndexMap<AccountId, Account>, usize) -> T,
    ) -> T {
        let preview = self.preview.lock().await;
        let config = self.config.read().await;
        let running = Self::running_widget_count(&config, *preview);
        drop(preview);
        let store = self.secret_store.read().await;
        read(config.scenes(), store.accounts(), running)
    }

    /// The scene previewed, if any; hold the guard before taking the config lock.
    #[cfg(test)]
    pub(crate) async fn lock_preview(&self) -> tokio::sync::MutexGuard<'_, Option<SceneId>> {
        self.preview.lock().await
    }

    /// Holds a package reload off this edit, or refuses the edit once a reload
    /// has held the scenes too long.
    async fn begin_edit(&self) -> Result<RwLockReadGuard<'_, ()>, SceneError> {
        self.coordinator
            .begin_scene_edit()
            .await
            .map_err(|_| SceneError::Reloading)
    }

    /// Every scene in cycling order.
    pub(crate) async fn scenes(&self) -> Vec<Scene> {
        self.config
            .read()
            .await
            .scenes()
            .values()
            .cloned()
            .collect()
    }

    /// Hears of every saved change to the scenes, whoever made it.
    pub(crate) async fn subscribe_scenes(&self) -> broadcast::Receiver<WidgetSceneMap> {
        self.config.read().await.subscribe_scenes_change()
    }

    /// Changes whenever the installed widgets do.
    pub(crate) fn subscribe_installed(&self) -> watch::Receiver<()> {
        self.registry.subscribe_swaps()
    }

    /// The name the widget `uid`'s package gives it, if it is installed.
    pub(crate) fn widget_name(&self, uid: &Uuid) -> Option<String> {
        self.registry.name(uid)
    }

    /// The installed widgets with the sizes this device can place them at.
    pub(crate) fn installed_widgets(&self) -> Vec<InstalledWidget> {
        let platform = PlatformDescriptor::from(&self.capabilities);
        self.registry
            .list()
            .into_iter()
            .map(|info| InstalledWidget {
                uid: info.manifest.uid,
                sizes: platform.supported_sizes(&info.manifest.supported_viewports),
                name: info.manifest.name,
            })
            .collect()
    }

    /// How many more widgets the device can run.
    pub(crate) async fn widget_room(&self) -> usize {
        let preview = self.preview.lock().await;
        let config = self.config.read().await;
        MAX_RUNNING_WIDGETS.saturating_sub(Self::running_widget_count(&config, *preview))
    }

    /// The widgets running: those of the enabled scenes, and of a disabled scene being previewed.
    fn running_widget_count(config: &ConfigHandle, preview: Option<SceneId>) -> usize {
        let preview_widget_count = preview
            .and_then(|id| config.scenes().get(&id))
            .filter(|scene| !scene.enabled) // Enabled previews are already included in active_widget_count().
            .map_or(0, |scene| scene.widgets.len());
        config.active_widget_count() + preview_widget_count
    }

    /// Refuses `additional_widgets` more running widgets than the device runs at once.
    fn require_widget_capacity(
        config: &ConfigHandle,
        preview: Option<SceneId>,
        additional_widgets: usize,
    ) -> Result<(), SceneError> {
        let running = Self::running_widget_count(config, preview);
        if fits_running_widgets(running, additional_widgets) {
            return Ok(());
        }
        tracing::warn!(
            "Running widget limit: {running} running, {additional_widgets} more asked for, maximum {MAX_RUNNING_WIDGETS}",
        );
        Err(SceneError::OverCapacity)
    }

    /// Refuses placing the widget `uid` at `placement`, where the display or the widget lacks that size.
    fn require_size(&self, uid: &Uuid, placement: &WidgetPlacement) -> Result<(), SceneError> {
        let descriptor = PlatformDescriptor::from(&self.capabilities)
            .descriptor_for_placement(placement)
            .ok_or(SceneError::SizeNotSupported)?;
        if !self.registry.supports_viewport(uid, &descriptor) {
            tracing::warn!("Widget {uid} does not support the requested size");
            return Err(SceneError::WidgetLacksSize(*uid));
        }
        Ok(())
    }

    /// Refreshes the compositor's scenes from the config.
    pub(crate) async fn refresh_compositor_scenes(&self) {
        let preview = *self.preview.lock().await;
        let config = self.config.read().await;
        self.show_scenes(&config, preview);
    }

    /// Hands `config`'s scenes to the compositor. With no preview held this pushes
    /// the full cycling list; while a preview is active it instead pins that single scene
    /// so cycling and drag stay off.
    fn show_scenes(&self, config: &ConfigHandle, preview: Option<SceneId>) {
        if let Some(preview) = preview
            && let Some(scene) = config.scenes().get(&preview)
        {
            // Other edits are picked up by the full refresh when the preview ends.
            self.coordinator.pin_preview_scene(scene);
            return;
        }
        self.coordinator.refresh_scene_cycling(config.scenes());
    }

    /// Makes `edit` to the scenes and saves them. Where either fails, the scenes go back
    /// to what they were, so what runs stays what the device would load after a restart.
    /// A failed save has already announced the change, so the scene subscribers
    /// and the compositor, which shows `preview` as the scene previewed, hear of the scenes as before.
    async fn edit_scenes<T, E>(
        &self,
        config: &mut ConfigHandle,
        preview: Option<SceneId>,
        edit: impl FnOnce(&mut ConfigHandle) -> Result<T, E>,
        save_failed: impl FnOnce() -> E,
    ) -> Result<T, E> {
        let checkpoint = config.scene_checkpoint();
        let edited = match edit(config) {
            Ok(edited) => edited,
            Err(error) => {
                config.discard_scene_edit(checkpoint);
                return Err(error);
            }
        };
        if let Err(e) = config.save().await {
            tracing::warn!("Failed to save the scenes: {e}");
            config.restore_scenes(checkpoint.scenes);
            self.show_scenes(config, preview);
            return Err(save_failed());
        }
        Ok(edited)
    }

    /// Switches a scene on or off, starting or stopping its widgets.
    pub(crate) async fn switch_scene(
        &self,
        scene_id: SceneId,
        enabled: bool,
    ) -> Result<(), SceneError> {
        self.set_scene(scene_id, enabled, CycleChange::Keep).await
    }

    /// Switches a scene on or off and sets how long it shows, `None` for the default.
    pub(crate) async fn update_scene(
        &self,
        scene_id: SceneId,
        enabled: bool,
        cycle_duration: Option<Duration>,
    ) -> Result<(), SceneError> {
        if cycle_duration.is_some_and(|duration| duration < Scene::MIN_CYCLE_DURATION) {
            return Err(SceneError::CycleTooShort);
        }
        self.set_scene(scene_id, enabled, CycleChange::Set(cycle_duration))
            .await
    }

    async fn set_scene(
        &self,
        scene_id: SceneId,
        enabled: bool,
        cycle: CycleChange,
    ) -> Result<(), SceneError> {
        let _edit = self.begin_edit().await?;
        let (stop, start) = {
            let preview = self.preview.lock().await;
            let previewing = *preview == Some(scene_id);
            let mut config = self.config.write().await;
            let (scene_to_stop, became_enabled) = self
                .edit_scenes(
                    &mut config,
                    *preview,
                    |config| {
                        let stored = config
                            .scenes()
                            .get(&scene_id)
                            .ok_or(SceneError::SceneNotFound(scene_id))?;
                        if enabled && !stored.enabled {
                            let additional_widgets = if previewing {
                                // The disabled scene's widgets are already counted by its preview.
                                0
                            } else {
                                stored.widgets.len()
                            };
                            Self::require_widget_capacity(config, *preview, additional_widgets)?;
                        }
                        let scene = config
                            .scenes_mut()
                            .get_mut(&scene_id)
                            .expect("BUG: scene existence checked above");
                        let was_enabled = scene.enabled;
                        scene.enabled = enabled;
                        if let CycleChange::Set(duration) = cycle {
                            scene.cycle_duration = duration;
                        }
                        let was_shown = was_enabled || previewing;
                        let is_shown = enabled || previewing;
                        let scene_to_stop = (was_shown && !is_shown).then(|| scene.clone());
                        Ok((scene_to_stop, !was_enabled && enabled))
                    },
                    || SceneError::SaveFailed,
                )
                .await?;
            match scene_to_stop {
                Some(scene) => (
                    Some(self.coordinator.enqueue_scene_stop(&scene).await),
                    false,
                ),
                None => (None, became_enabled),
            }
        };

        if let Some(stop) = stop {
            stop.wait().await;
        } else if start {
            self.coordinator
                .spawn_configured_scene_widgets(&self.config, scene_id)
                .await;
        }
        self.refresh_compositor_scenes().await;
        Ok(())
    }

    /// Deletes a scene and its widgets, waiting up to [`PREVIEW_RELEASE_WAIT`] for a preview of it to end.
    pub(crate) async fn delete_scene(&self, scene_id: SceneId) -> Result<(), SceneError> {
        self.wait_for_preview_release(scene_id).await;

        let _edit = self.begin_edit().await?;
        let preview = self.preview.lock().await;
        if preview.as_ref() == Some(&scene_id) {
            return Err(SceneError::Previewed);
        }

        let stop = {
            let mut config = self.config.write().await;
            let removed = self
                .edit_scenes(
                    &mut config,
                    *preview,
                    |config| {
                        config
                            .scenes_mut()
                            .shift_remove(&scene_id)
                            .ok_or(SceneError::SceneNotFound(scene_id))
                    },
                    || SceneError::SaveFailed,
                )
                .await?;
            self.coordinator.enqueue_scene_delete(&removed).await
        };
        drop(preview);

        stop.wait().await;
        self.refresh_compositor_scenes().await;
        Ok(())
    }

    /// Moves a scene to `to_index` in the cycling order.
    pub(crate) async fn reorder_scene(
        &self,
        scene_id: SceneId,
        to_index: usize,
    ) -> Result<(), SceneError> {
        let _edit = self.begin_edit().await?;
        {
            let preview = self.preview.lock().await;
            let mut config = self.config.write().await;
            self.edit_scenes(
                &mut config,
                *preview,
                |config| {
                    let from_index = config
                        .scenes()
                        .get_index_of(&scene_id)
                        .ok_or(SceneError::SceneNotFound(scene_id))?;
                    let len = config.scenes().len();
                    if to_index >= len {
                        return Err(SceneError::PositionPastEnd {
                            index: to_index,
                            len,
                        });
                    }
                    config.scenes_mut().move_index(from_index, to_index);
                    Ok(())
                },
                || SceneError::SaveFailed,
            )
            .await?;
        }
        self.refresh_compositor_scenes().await;
        Ok(())
    }

    /// Opens a preview of `scene_id`: the compositor shows it alone, its widgets running
    /// even while it is off, until the returned hold is dropped. One scene is previewed at a time.
    pub(crate) async fn begin_preview(&self, scene_id: SceneId) -> Result<PreviewHold, SceneError> {
        let _edit = self.begin_edit().await?;
        let was_disabled = {
            let mut preview = self.preview.lock().await;
            if preview.is_some() {
                return Err(SceneError::PreviewBusy);
            }
            let config = self.config.read().await;
            let scene = config
                .scenes()
                .get(&scene_id)
                .ok_or(SceneError::SceneNotFound(scene_id))?;
            if !scene.enabled {
                Self::require_widget_capacity(&config, None, scene.widgets.len())?;
            }
            *preview = Some(scene_id);
            !scene.enabled
        };
        let hold = PreviewHold {
            coordinator: Arc::clone(&self.coordinator),
            config: Arc::clone(&self.config),
            preview: Arc::clone(&self.preview),
            released: Arc::clone(&self.preview_released),
        };
        if was_disabled {
            self.coordinator
                .spawn_configured_scene_widgets(&self.config, scene_id)
                .await;
        }
        self.refresh_compositor_scenes().await;
        Ok(hold)
    }

    /// How the scenes cycle.
    pub(crate) async fn scene_cycling(&self) -> SceneCycling {
        self.config.read().await.scene_cycling().clone()
    }

    /// Saves how the scenes cycle and hands it to the compositor.
    pub(crate) async fn set_scene_cycling(&self, cycling: SceneCycling) -> Result<(), SceneError> {
        if cycling.automatic_cycling_default_duration < Scene::MIN_CYCLE_DURATION {
            return Err(SceneError::CycleTooShort);
        }
        let _edit = self.begin_edit().await?;
        let mut config = self.config.write().await;
        config.set_scene_cycling(cycling.clone());
        config.save().await.map_err(|error| {
            tracing::warn!("Failed to save the scenes: {error}");
            SceneError::SaveFailed
        })?;
        drop(config);
        if let Err(error) = self
            .coordinator
            .compositor()
            .set_scene_cycling_config(cycling)
        {
            tracing::warn!(%error, "failed to apply scene cycling config");
        }
        Ok(())
    }

    /// Refuses a scene of `kind` that the display has no way to show.
    fn require_kind(&self, kind: &SceneKind) -> Result<(), SceneError> {
        match kind {
            SceneKind::Combined => require_slot_grid(&self.capabilities),
            SceneKind::Fullscreen => Ok(()),
        }
    }

    /// Returns once `scene_id` is not being previewed, or after [`PREVIEW_RELEASE_WAIT`].
    /// Holds no lock while waiting, as the release itself needs `preview`.
    async fn wait_for_preview_release(&self, scene_id: SceneId) {
        let wait = async {
            loop {
                // Hears `notify_waiters` from creation, so a release during the check still wakes it.
                let released = self.preview_released.notified();
                if self.preview.lock().await.as_ref() != Some(&scene_id) {
                    return;
                }
                released.await;
            }
        };
        // The caller re-checks under its locks, so running out of time needs no handling here.
        let _ = time::timeout(PREVIEW_RELEASE_WAIT, wait).await;
    }
}

/// Holds a scene preview open. Dropping it, as a client going away does,
/// stops the scene's widgets if it is off and restores scene cycling,
/// then frees the preview for another.
pub(crate) struct PreviewHold {
    coordinator: Arc<Coordinator>,
    config: Arc<RwLock<ConfigHandle>>,
    preview: Arc<Mutex<Option<SceneId>>>,
    released: Arc<Notify>,
}

impl Drop for PreviewHold {
    fn drop(&mut self) {
        let coordinator = Arc::clone(&self.coordinator);
        let config = Arc::clone(&self.config);
        let preview = Arc::clone(&self.preview);
        let released = Arc::clone(&self.released);
        tokio::spawn(async move {
            let mut preview = preview.lock().await;
            let stop = {
                let config = config.read().await;
                match preview.as_ref().and_then(|id| config.scenes().get(id)) {
                    Some(scene) if !scene.enabled => {
                        Some(coordinator.enqueue_scene_stop(scene).await)
                    }
                    _ => None,
                }
            };
            if let Some(stop) = stop {
                stop.wait().await;
            }
            let config = config.read().await;
            coordinator.refresh_scene_cycling(config.scenes());
            // Release after restoration so a successor cannot pin before it.
            preview.take();
            released.notify_waiters();
        });
    }
}

/// What a saved layout makes its scene: full screen while a full size widget fills it,
/// combined otherwise, an empty scene included.
fn kind_held_by<'a>(widgets: impl IntoIterator<Item = &'a Widget>) -> SceneKind {
    let filled = widgets
        .into_iter()
        .any(|widget| widget.placement == WidgetPlacement::Fullscreen);
    if filled {
        SceneKind::Fullscreen
    } else {
        SceneKind::Combined
    }
}

/// What a switch does to how long the scene shows.
#[derive(Debug, Clone, Copy)]
enum CycleChange {
    Keep,
    /// `None` for the default.
    Set(Option<Duration>),
}

/// Refuses `widget` where it reaches past the grid or onto another widget of `scene`.
/// `exclude` is the widget's own id when it moves, so it does not run into itself.
fn check_placement(
    scene: &Scene,
    widget: &Widget,
    exclude: Option<WidgetId>,
) -> Result<(), SceneError> {
    if !widget.in_bounds() {
        tracing::warn!(
            "Widget at ({},{}) size {:?} is out of grid bounds",
            widget.position.row,
            widget.position.col,
            widget.placement,
        );
        return Err(SceneError::OutOfBounds);
    }
    let occupied = scene
        .widgets
        .iter()
        .any(|(id, existing)| exclude != Some(*id) && existing.overlaps(widget));
    if occupied {
        return Err(SceneError::Occupied);
    }
    Ok(())
}

/// Refuses a combined scene on a display with no slot grid to lay one out on.
fn require_slot_grid(caps: &HardwareCapabilities) -> Result<(), SceneError> {
    if caps.slot_grid.is_none() {
        return Err(SceneError::NoSlotGrid);
    }
    Ok(())
}

/// Where in `params` a picture is named that `store` no longer holds.
/// A picture the widget's `saved` params already name passes unchecked: the upload sweep keeps every file
/// the config names, and one a data partition reset lost must not stop the widget from being moved.
/// Call with the config write lock held, so the sweep cannot delete a file between this check and the save.
fn missing_pictures(
    manifest: &Manifest,
    params: &BTreeMap<ParamKey, ParamValue>,
    saved: Option<&BTreeMap<ParamKey, ParamValue>>,
    store: &UploadStore,
) -> Vec<String> {
    let already_saved: BTreeSet<FileHash> = saved
        .map(|saved| bmc_field_schema::file_refs(&manifest.params, saved))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, hash)| hash)
        .collect();
    bmc_field_schema::file_refs(&manifest.params, params)
        .into_iter()
        .filter(|(_, hash)| !already_saved.contains(hash) && !store.contains(hash))
        .map(|(path, _)| path)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
