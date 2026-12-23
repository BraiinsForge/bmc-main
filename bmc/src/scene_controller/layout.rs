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

//! Saving a scene's whole layout at once, as an overlay's scene editor drafts it.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use bmc_field_schema::MissingValues;
use uuid::Uuid;

use crate::compositor::WidgetInstanceKey;
use crate::scene::{
    Scene, SceneId, SceneKind, Widget, WidgetId, WidgetPlacement, WidgetPosition, WidgetSize,
};

use super::{
    SceneController, SceneError, check_placement, kind_held_by, missing_pictures, viewport_shape,
};

/// A widget of a layout: one the scene holds, named by `id`, or a new one with its defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayoutWidget {
    pub(crate) id: Option<WidgetId>,
    pub(crate) widget_type: Uuid,
    pub(crate) size: WidgetSize,
    pub(crate) position: WidgetPosition,
}

/// The scene a layout is saved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayoutTarget {
    /// A new scene, switched on and last in the cycling order.
    New,
    /// The scene `id`, as [`revision`] found it when the layout was drafted.
    Existing { id: SceneId, revision: u32 },
}

/// Changes whenever the scene's widgets, their places or its kind change, so a save
/// drafted from an older layout is refused rather than undoing an edit made meanwhile.
/// Only the parts a layout replaces count: a widget's settings stay as they are saved.
pub(crate) fn revision(scene: &Scene) -> u32 {
    let mut hasher = DefaultHasher::new();
    (scene.kind == SceneKind::Fullscreen).hash(&mut hasher);
    for widget in scene.widgets.values() {
        widget.id.as_uuid().hash(&mut hasher);
        widget.widget_type_id.hash(&mut hasher);
        widget.placement.row_span().hash(&mut hasher);
        widget.placement.col_span().hash(&mut hasher);
        widget.position.row.hash(&mut hasher);
        widget.position.col.hash(&mut hasher);
    }
    let [low @ .., _, _, _, _] = hasher.finish().to_le_bytes();
    u32::from_le_bytes(low)
}

impl SceneController {
    /// Saves `target` holding exactly `widgets`, whole or not at all, and starts, moves
    /// and stops its widgets to match; returns the scene's id.
    pub(crate) async fn save_layout(
        &self,
        target: LayoutTarget,
        widgets: Vec<LayoutWidget>,
    ) -> Result<SceneId, SceneError> {
        let _edit = self.begin_edit().await?;
        let (saved_id, stops, registrations) = {
            let preview = self.preview.lock().await;
            let mut config = self.config.write().await;
            let accounts = self.secret_store.read().await;
            let (before, saved) = self
                .edit_scenes(
                    &mut config,
                    *preview,
                    |config| {
                        let before = match target {
                            LayoutTarget::New => None,
                            LayoutTarget::Existing {
                                id,
                                revision: drafted,
                            } => {
                                let scene = config
                                    .scenes()
                                    .get(&id)
                                    .ok_or(SceneError::SceneNotFound(id))?;
                                if revision(scene) != drafted {
                                    return Err(SceneError::Conflict);
                                }
                                Some(scene.clone())
                            }
                        };
                        let scene = self.laid_out(before.as_ref(), widgets)?;
                        if scene.enabled || *preview == Some(scene.id) {
                            let running = before.as_ref().map_or(0, |before| before.widgets.len());
                            Self::require_widget_capacity(
                                config,
                                *preview,
                                scene.widgets.len().saturating_sub(running),
                            )?;
                        }
                        config.scenes_mut().insert(scene.id, scene.clone());
                        Ok((before, scene))
                    },
                    || SceneError::SaveFailed,
                )
                .await?;
            let showing = saved.enabled || *preview == Some(saved.id);
            let before_widgets = before.map(|before| before.widgets).unwrap_or_default();
            let mut stops = Vec::new();
            for gone in before_widgets
                .keys()
                .filter(|id| !saved.widgets.contains_key(*id))
            {
                stops.push(
                    self.coordinator
                        .enqueue_widget_delete(WidgetInstanceKey::new(gone.as_uuid()))
                        .await,
                );
            }
            let mut registrations = Vec::new();
            for widget in saved.widgets.values() {
                let resized = match before_widgets.get(&widget.id) {
                    Some(old) if old.placement == widget.placement => continue,
                    Some(_) => true,
                    None => false,
                };
                if resized && showing {
                    stops.push(
                        self.coordinator
                            .enqueue_widget_replacement(WidgetInstanceKey::new(widget.id.as_uuid()))
                            .await,
                    );
                }
                registrations.extend(self.coordinator.enqueue_configured_widget_registration(
                    &config,
                    accounts.accounts(),
                    saved.id,
                    widget.id,
                ));
            }
            (saved.id, stops, registrations)
        };
        for stop in stops {
            stop.wait().await;
        }
        for registration in registrations {
            self.coordinator
                .finish_widget_registration(&self.config, saved_id, registration)
                .await;
        }
        self.refresh_compositor_scenes().await;
        Ok(saved_id)
    }

    /// `before`, or a new scene, laid out with `widgets`, each checked as an edit of one widget is.
    fn laid_out(
        &self,
        before: Option<&Scene>,
        widgets: Vec<LayoutWidget>,
    ) -> Result<Scene, SceneError> {
        let mut scene = before.cloned().unwrap_or_else(Scene::combined);
        scene.widgets.clear();
        for laid in widgets {
            let widget = self.laid_out_widget(before, laid)?;
            if scene.widgets.contains_key(&widget.id) {
                return Err(SceneError::WidgetTwice(widget.id));
            }
            check_placement(&scene, &widget, None)?;
            scene.widgets.insert(widget.id, widget);
        }
        scene.kind = kind_held_by(scene.widgets.values());
        self.require_kind(&scene.kind)?;
        Ok(scene)
    }

    /// The widget `laid` names in `before` at its new place, or a new one with its defaults.
    /// A widget left at its size keeps it, even one whose package is gone.
    fn laid_out_widget(
        &self,
        before: Option<&Scene>,
        laid: LayoutWidget,
    ) -> Result<Widget, SceneError> {
        let placement = WidgetPlacement::from(laid.size);
        let (mut widget, resized) = if let Some(id) = laid.id {
            let mut widget = before
                .and_then(|before| before.widgets.get(&id))
                .cloned()
                .ok_or(SceneError::WidgetNotFound(id))?;
            if widget.widget_type_id != laid.widget_type {
                return Err(SceneError::WidgetTypeChanged(id));
            }
            let resized = widget.placement != placement;
            widget.position = laid.position;
            widget.placement = placement;
            (widget, resized)
        } else {
            (
                self.new_widget(laid.widget_type, laid.position, placement)?,
                true,
            )
        };
        if resized {
            self.require_size(&widget.widget_type_id, &widget.placement)?;
            widget.viewport_shape = viewport_shape(&self.capabilities);
        }
        Ok(widget)
    }

    /// A widget of type `uid` with the settings its package gives a new one.
    fn new_widget(
        &self,
        uid: Uuid,
        position: WidgetPosition,
        placement: WidgetPlacement,
    ) -> Result<Widget, SceneError> {
        let info = self
            .registry
            .get(&uid)
            .ok_or(SceneError::WidgetNotInstalled(uid))?;
        let manifest = &info.manifest;
        let params = bmc_field_schema::validate_values(
            &manifest.params,
            &BTreeMap::new(),
            MissingValues::Default,
        )
        .map_err(|violations| {
            tracing::warn!(%uid, ?violations, "a widget's defaults do not validate");
            SceneError::DefaultsRefused(uid)
        })?;
        if !missing_pictures(manifest, &params, None, &self.upload_store).is_empty() {
            return Err(SceneError::PictureMissing(uid));
        }
        let mut widget = Widget::new(uid, params, position, placement);
        widget.params_version = Some(manifest.version.clone());
        Ok(widget)
    }
}
