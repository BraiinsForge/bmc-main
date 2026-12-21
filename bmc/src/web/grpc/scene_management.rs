// Copyright (C) 2025  Braiins Systems s.r.o.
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

mod held_files;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::str::FromStr as _;
use std::sync::Arc;
use std::time::Duration;

use bmc_field_schema::{MissingValues, UnreadableValue};
use bmc_grpc::web;
use bmc_grpc::web::SceneManagementService as GrpcSceneManagementService;
use bmc_intl::{Intl, format_message};
use bmc_widget_manifest::{
    ArrayParam, BooleanParam, CredentialKey, DoubleParam, EnumControl, FileFormat, FileParam,
    IntegerParam, ListItems, ObjectParam, ParamDefinition, ParamKind, RowUniqueness, ScalarField,
    ScalarKind, StringParam, TimezoneParam,
};
use buffa::EnumValue;
use buffa_types::google::protobuf::{Empty, StringValue};
use connectrpc::{
    ConnectError, RequestContext, Response, ServiceRequest, ServiceResult, ServiceStream,
};
use futures::stream::StreamExt;
use indexmap::IndexMap;
use tokio::sync::{Mutex, Notify, RwLock, RwLockReadGuard};
use tokio::time;
use tokio_stream::wrappers::IntervalStream;
use uuid::Uuid;

use bmc_platform::HardwareCapabilities;

use crate::compositor::WidgetInstanceKey;
use crate::config::{ConfigHandle, MAX_RUNNING_WIDGETS, fits_running_widgets};
use crate::credential;
use crate::data::{Account, AccountId, SceneCycling, SceneCyclingTransition};
use crate::led_coordinator::{Layer, LedCoordinatorHandle};
use crate::scene;
use crate::secret_store::SecretStoreHandle;
use crate::web::grpc::intl::{intl, intl_from_headers};
use crate::web::grpc::shared::{
    FieldViolations, bad_request, internal_error, missing_value, unchecked_field, violation_message,
};
use crate::widget::coordinator::{PendingWidgetRegistration, WidgetStopBatch};
use crate::widget::install_confirm::Requester;
use crate::widget::{Coordinator, WidgetRegistry};
use held_files::require_held_files;

pub(crate) struct PlatformDescriptor {
    fullscreen: crate::widget::ViewportDescriptor,
    slot_sizes: Vec<(web::WidgetSize, crate::widget::ViewportDescriptor)>,
}

fn slot_size_descriptors() -> Vec<(web::WidgetSize, crate::widget::ViewportDescriptor)> {
    [
        web::WidgetSize::Small,
        web::WidgetSize::Medium,
        web::WidgetSize::Large,
    ]
    .into_iter()
    .map(|size| {
        let descriptor = match scene::WidgetPlacement::try_from(size) {
            Ok(scene::WidgetPlacement::SlotSpan(span)) => {
                crate::widget::slot_span_descriptor(span.columns, span.rows)
            }
            Ok(scene::WidgetPlacement::Fullscreen) | Err(UnsupportedWidgetSize) => None,
        }
        .expect("BUG: slot size labels resolve to slot span descriptors");
        (size, descriptor)
    })
    .collect()
}

#[cfg(test)]
fn bmc100_platform_descriptor() -> PlatformDescriptor {
    PlatformDescriptor::from(
        &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100).capabilities(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("unsupported widget size label")]
pub struct UnsupportedWidgetSize;

impl TryFrom<web::WidgetSize> for scene::WidgetPlacement {
    type Error = UnsupportedWidgetSize;

    fn try_from(size: web::WidgetSize) -> Result<Self, Self::Error> {
        match size {
            web::WidgetSize::Small => Ok(Self::SlotSpan(scene::SlotSpan {
                columns: 1,
                rows: 1,
            })),
            web::WidgetSize::Medium => Ok(Self::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 1,
            })),
            web::WidgetSize::Large => Ok(Self::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 2,
            })),
            web::WidgetSize::Full => Ok(Self::Fullscreen),
            web::WidgetSize::Unspecified => Err(UnsupportedWidgetSize),
        }
    }
}

impl TryFrom<&scene::WidgetPlacement> for web::WidgetSize {
    type Error = UnsupportedWidgetSize;

    fn try_from(placement: &scene::WidgetPlacement) -> Result<Self, Self::Error> {
        match placement {
            scene::WidgetPlacement::Fullscreen => Ok(Self::Full),
            scene::WidgetPlacement::SlotSpan(s) => match (s.columns, s.rows) {
                (1, 1) => Ok(Self::Small),
                (2, 1) => Ok(Self::Medium),
                (2, 2) => Ok(Self::Large),
                _ => Err(UnsupportedWidgetSize),
            },
        }
    }
}

impl PlatformDescriptor {
    fn descriptor_for_size(
        &self,
        size: web::WidgetSize,
    ) -> Option<crate::widget::ViewportDescriptor> {
        if size == web::WidgetSize::Full {
            return Some(self.fullscreen);
        }
        self.slot_sizes
            .iter()
            .find_map(|(label, descriptor)| (*label == size).then_some(*descriptor))
    }

    fn descriptor_for_placement(
        &self,
        placement: &scene::WidgetPlacement,
    ) -> Option<crate::widget::ViewportDescriptor> {
        web::WidgetSize::try_from(placement)
            .ok()
            .and_then(|size| self.descriptor_for_size(size))
    }
}

impl From<&HardwareCapabilities> for PlatformDescriptor {
    fn from(caps: &HardwareCapabilities) -> Self {
        let fullscreen = crate::widget::ViewportDescriptor {
            viewport_shape: widget_viewport_shape_from_caps(caps),
            width: caps.display.width,
            height: caps.display.height,
            dpi: caps.display.dpi,
        };
        let slot_sizes = if caps.slot_grid.is_some() {
            slot_size_descriptors()
        } else {
            Vec::new()
        };
        Self {
            fullscreen,
            slot_sizes,
        }
    }
}

fn invalid_scene_id(intl: &Intl, input: &str) -> ConnectError {
    tracing::warn!("Invalid scene ID {input:?}");
    ConnectError::invalid_argument(format_message!(
        intl,
        default_message: "Invalid scene ID!",
        description: "Error for a request naming a scene by a malformed ID",
    ))
}

fn invalid_widget_id(intl: &Intl, input: &str) -> ConnectError {
    tracing::warn!("Invalid widget ID {input:?}");
    ConnectError::invalid_argument(format_message!(
        intl,
        default_message: "Invalid widget ID!",
        description: "Error for a request naming a widget by a malformed ID",
    ))
}

fn scene_not_found(intl: &Intl, id: impl Display) -> ConnectError {
    tracing::warn!("Scene {id} not found");
    ConnectError::not_found(format_message!(
        intl,
        default_message: "Scene not found!",
        description: "Error when a scene no longer exists on the device",
    ))
}

fn widget_not_found(intl: &Intl, id: impl Display) -> ConnectError {
    tracing::warn!("Widget {id} not found");
    ConnectError::not_found(format_message!(
        intl,
        default_message: "Widget not found!",
        description: "Error when a widget no longer exists on the device",
    ))
}

fn widget_not_installed(intl: &Intl) -> ConnectError {
    ConnectError::failed_precondition(format_message!(
        intl,
        default_message: "This widget is not installed.",
        description: "Error when adding or editing a widget whose package is gone from the device",
    ))
}

fn size_not_supported(intl: &Intl) -> ConnectError {
    ConnectError::failed_precondition(format_message!(
        intl,
        default_message: "This device does not support that size.",
        description: "Error when placing a widget at a size the display has no slot for",
    ))
}

fn widget_lacks_size(intl: &Intl, widget_type: impl Display) -> ConnectError {
    tracing::warn!("Widget {widget_type} does not support the requested size");
    ConnectError::failed_precondition(format_message!(
        intl,
        default_message: "This widget does not support that size.",
        description: "Error when placing a widget at a size it cannot draw itself in",
    ))
}

fn cycle_duration_too_short(intl: &Intl) -> ConnectError {
    ConnectError::invalid_argument(format_message!(
        intl,
        default_message: "{count, plural, one {The duration must be at least {count} second.} other {The duration must be at least {count} seconds.}}",
        description: "Error when setting how long a scene shows; count is the fewest seconds allowed",
        values: { count: scene::Scene::MIN_CYCLE_DURATION.as_secs() },
    ))
}

fn reject_combined_when_no_slot_grid(
    intl: &Intl,
    caps: &HardwareCapabilities,
) -> Result<(), ConnectError> {
    if caps.slot_grid.is_none() {
        return Err(ConnectError::failed_precondition(format_message!(
            intl,
            default_message: "This device does not support combined scenes.",
            description: "Error when using a combined scene on a device whose screen has no slots",
        )));
    }
    Ok(())
}

fn widget_viewport_shape_from_caps(
    caps: &HardwareCapabilities,
) -> bmc_widget_manifest::ViewportShape {
    use crate::compositor::DisplayShape as Caps;
    use bmc_widget_manifest::ViewportShape as Manifest;
    match caps.display.shape {
        Caps::Rectangular => Manifest::Rectangular,
        Caps::Round => Manifest::Round,
    }
}

fn stamp_widget_viewport_shape_from_caps(widget: &mut scene::Widget, caps: &HardwareCapabilities) {
    widget.viewport_shape = widget_viewport_shape_from_caps(caps);
}

pub(crate) fn supported_sizes_for_constraints(
    platform: &PlatformDescriptor,
    constraints: &[bmc_widget_manifest::WidgetViewportConstraint],
) -> Vec<web::WidgetSize> {
    platform
        .slot_sizes
        .iter()
        .filter_map(|(size, descriptor)| {
            constraints
                .iter()
                .any(|c| descriptor.matched_by(c))
                .then_some(*size)
        })
        .chain(
            constraints
                .iter()
                .any(|c| platform.fullscreen.matched_by(c))
                .then_some(web::WidgetSize::Full),
        )
        .collect()
}

/// Wrap FieldViolations into InvalidArgument + BadRequest details. Callers
/// must check `is_empty()` themselves — this builds the error unconditionally.
fn bad_request_status(intl: &Intl, violations: FieldViolations) -> ConnectError {
    bad_request(intl, violations.into())
}

fn live_params_status(intl: &Intl, error: &crate::compositor::CompositorError) -> ConnectError {
    tracing::warn!("Failed to push live params to a widget: {error}");
    ConnectError::internal(format_message!(
        intl,
        default_message: "Failed to apply the settings to the widget!",
        description: "Error when a running widget did not take its changed settings",
    ))
}

fn parse_uuid_field(
    intl: &Intl,
    s: &str,
    path: &str,
    violations: &mut FieldViolations,
) -> Option<Uuid> {
    if let Ok(uuid) = Uuid::parse_str(s) {
        Some(uuid)
    } else {
        tracing::warn!("Invalid ID {s:?} at {path}");
        violations.push(
            path.to_owned(),
            format_message!(
                intl,
                default_message: "Invalid ID!",
                description: "Error on a form field holding a malformed ID",
            ),
        );
        None
    }
}

fn parse_grid_axis(
    intl: &Intl,
    value: u32,
    path: &str,
    violations: &mut FieldViolations,
) -> Option<u8> {
    if let Ok(v) = u8::try_from(value) {
        Some(v)
    } else {
        tracing::warn!("Slot {value} at {path} does not fit in u8");
        violations.push(
            path.to_owned(),
            format_message!(
                intl,
                default_message: "This slot does not exist!",
                description: "Error on a widget's row or column in a combined scene",
            ),
        );
        None
    }
}

fn parse_widget_size(
    intl: &Intl,
    size: EnumValue<web::WidgetSize>,
    path: &str,
    violations: &mut FieldViolations,
) -> Option<scene::WidgetPlacement> {
    match size {
        EnumValue::Known(web::WidgetSize::Unspecified) => {
            violations.push(
                path.to_owned(),
                format_message!(
                    intl,
                    default_message: "Choose a widget size",
                    description: "Error on a widget's size left unset",
                ),
            );
            None
        }
        EnumValue::Unknown(value) => {
            tracing::warn!("Unknown widget size {value} at {path}");
            violations.push(
                path.to_owned(),
                format_message!(
                    intl,
                    default_message: "This device does not support that size.",
                    description: "Error on a widget's size when the request names a size this firmware does not know",
                ),
            );
            None
        }
        EnumValue::Known(size) => scene::WidgetPlacement::try_from(size).ok(),
    }
}

struct ParsedAddFullscreenShape {
    config: web::WidgetConfig,
    widget_uid: Uuid,
}

fn parse_add_fullscreen_shape(
    intl: &Intl,
    req: web::AddFullscreenSceneRequest,
) -> Result<ParsedAddFullscreenShape, ConnectError> {
    let mut shape = FieldViolations::new();
    let config = req.config.into_option().or_else(|| {
        shape.push("config", missing_value(intl));
        None
    });
    let widget_uid = config
        .as_ref()
        .and_then(|c| parse_uuid_field(intl, &c.widget_uid, "config.widget_uid", &mut shape));
    if !shape.is_empty() {
        return Err(bad_request_status(intl, shape));
    }

    match (config, widget_uid) {
        (Some(config), Some(widget_uid)) => Ok(ParsedAddFullscreenShape { config, widget_uid }),
        _ => Err(unchecked_field(intl)),
    }
}

struct ParsedAddWidgetShape {
    scene_id: Uuid,
    position: scene::WidgetPosition,
    placement: scene::WidgetPlacement,
    config_req: web::WidgetConfig,
    widget_uid: Uuid,
}

fn parse_add_widget_shape(
    intl: &Intl,
    req: web::AddWidgetRequest,
) -> Result<ParsedAddWidgetShape, ConnectError> {
    let mut shape = FieldViolations::new();

    let scene_id = parse_uuid_field(intl, &req.scene_id, "scene_id", &mut shape);
    let row = parse_grid_axis(intl, req.position.row, "position.row", &mut shape);
    let col = parse_grid_axis(intl, req.position.col, "position.col", &mut shape);
    let placement = parse_widget_size(intl, req.size, "size", &mut shape);
    let config_req = req.config.into_option().or_else(|| {
        shape.push("config", missing_value(intl));
        None
    });
    let widget_uid = config_req
        .as_ref()
        .and_then(|c| parse_uuid_field(intl, &c.widget_uid, "config.widget_uid", &mut shape));

    if !shape.is_empty() {
        return Err(bad_request_status(intl, shape));
    }

    match (scene_id, row, col, placement, config_req, widget_uid) {
        (
            Some(scene_id),
            Some(row),
            Some(col),
            Some(placement),
            Some(config_req),
            Some(widget_uid),
        ) => Ok(ParsedAddWidgetShape {
            scene_id,
            position: scene::WidgetPosition { row, col },
            placement,
            config_req,
            widget_uid,
        }),
        _ => Err(unchecked_field(intl)),
    }
}

struct ParsedUpdateWidgetShape {
    scene_id: Uuid,
    widget_id: Uuid,
    proto_position: web::WidgetPosition,
    position: scene::WidgetPosition,
    placement: scene::WidgetPlacement,
    /// `None` keeps the stored params as they are, unchecked against the manifest.
    params: Option<web::FieldValues>,
    /// `None` keeps the stored bindings rather than clearing them.
    credential_bindings: Option<web::CredentialBindings>,
}

struct ValidatedWidgetUpdate {
    widget: scene::Widget,
    placement_changed: bool,
    params_changed: bool,
}

struct PendingWidgetUpdateCompletion {
    scene_id: scene::SceneId,
    widget_id: scene::WidgetId,
    replacement: Option<WidgetStopBatch>,
    registration: Option<PendingWidgetRegistration>,
    retry_params: bool,
    response_error: Option<ConnectError>,
}

fn parse_update_widget_shape(
    intl: &Intl,
    req: web::UpdateWidgetRequest,
) -> Result<ParsedUpdateWidgetShape, ConnectError> {
    let mut shape = FieldViolations::new();

    let scene_id = parse_uuid_field(intl, &req.scene_id, "scene_id", &mut shape);
    let widget_id = parse_uuid_field(intl, &req.id, "id", &mut shape);
    let proto_position = req.position.into_option().unwrap_or_default();
    let row = parse_grid_axis(intl, proto_position.row, "position.row", &mut shape);
    let col = parse_grid_axis(intl, proto_position.col, "position.col", &mut shape);
    let placement = parse_widget_size(intl, req.size, "size", &mut shape);

    if !shape.is_empty() {
        return Err(bad_request_status(intl, shape));
    }

    match (scene_id, widget_id, row, col, placement) {
        (Some(scene_id), Some(widget_id), Some(row), Some(col), Some(placement)) => {
            Ok(ParsedUpdateWidgetShape {
                scene_id,
                widget_id,
                proto_position,
                position: scene::WidgetPosition { row, col },
                placement,
                params: req.params.into_option(),
                credential_bindings: req.credential_bindings.into_option(),
            })
        }
        _ => Err(unchecked_field(intl)),
    }
}

/// How long `remove_scene` waits for a preview of that scene to end before refusing.
/// A client that closed its preview looks live until the server sees the stream drop.
/// That took under 40 ms on the mock. The margin is for a slower Deck, which is unmeasured.
const PREVIEW_RELEASE_WAIT: Duration = Duration::from_secs(2);

/// Why a scene edit made outside a gRPC call did not happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SceneEditError {
    /// The widgets are being set up, or a scene to change is still previewed.
    Busy,
    SaveFailed,
}

fn holds_widget(scene: &scene::Scene, uid: Uuid) -> bool {
    scene
        .widgets
        .values()
        .any(|widget| widget.widget_type_id == uid)
}

#[derive(Clone)]
pub(crate) struct SceneManagementService {
    widget_registry: Arc<WidgetRegistry>,
    config_handle: Arc<RwLock<ConfigHandle>>,
    /// Lock order wherever both are held: `config_handle` first, then this.
    secret_store: Arc<RwLock<SecretStoreHandle>>,
    coordinator: Arc<Coordinator>,
    capabilities: HardwareCapabilities,
    led_coordinator: LedCoordinatorHandle,
    upload_store: Arc<crate::uploads::UploadStore>,
    /// Scene currently held open by a `preview_scene` stream. While set,
    /// that scene overrides normal compositor scene refreshes so edits made
    /// during a preview stay focused on it.
    ///
    /// **Lock order:** always acquire this mutex *before* `config_handle`.
    /// `PreviewGuard::drop` and every method on this service follows that
    /// order; without it tokio's write-preferring `RwLock` can deadlock
    /// under a queued config writer.
    preview_scene_id: Arc<Mutex<Option<scene::SceneId>>>,
    /// Signalled by `PreviewGuard` once it has released `preview_scene_id`.
    preview_released: Arc<Notify>,
}

impl SceneManagementService {
    pub(crate) fn new(
        widget_registry: Arc<WidgetRegistry>,
        config_handle: Arc<RwLock<ConfigHandle>>,
        secret_store: Arc<RwLock<SecretStoreHandle>>,
        coordinator: Arc<Coordinator>,
        capabilities: HardwareCapabilities,
        led_coordinator: LedCoordinatorHandle,
        upload_store: Arc<crate::uploads::UploadStore>,
    ) -> Self {
        let preview_scene_id = coordinator.preview_scene_state();
        Self {
            widget_registry,
            config_handle,
            secret_store,
            coordinator,
            capabilities,
            led_coordinator,
            upload_store,
            preview_scene_id,
            preview_released: Arc::new(Notify::new()),
        }
    }

    /// The app behind the configured widget `instance_id`, or `None` for an unknown instance.
    pub(crate) async fn requester(&self, instance_id: &str) -> Option<Requester> {
        let widget_id: Uuid = instance_id.parse().ok()?;
        let widget_uid = self
            .config_handle
            .read()
            .await
            .scenes()
            .values()
            .flat_map(|scene| scene.widgets.values())
            .find(|widget| widget.id.as_uuid() == widget_id)?
            .widget_type_id;
        let name = self.widget_name(widget_uid)?;
        Some(Requester {
            uid: widget_uid,
            name,
        })
    }

    /// The manifest name of the installed widget `uid`.
    pub(crate) fn widget_name(&self, uid: Uuid) -> Option<String> {
        let info = self.widget_registry.get(&uid)?;
        Some(info.manifest.name.clone())
    }

    /// The uid and manifest name of the widget the package `package` installed.
    pub(crate) fn installed_widget(&self, package: &str) -> Option<(Uuid, String)> {
        let info = self.widget_registry.installed_by_package(package)?;
        Some((info.manifest.uid, info.manifest.name))
    }

    /// The manifest name and version of the widget the package `package` installed.
    pub(crate) fn installed_widget_summary(&self, package: &str) -> Option<(String, String)> {
        let info = self.widget_registry.installed_by_package(package)?;
        Some((info.manifest.name, info.manifest.version.to_string()))
    }

    /// How many scenes hold at least one instance of the widget `uid`.
    pub(crate) async fn scenes_with_widget(&self, uid: Uuid) -> usize {
        self.config_handle
            .read()
            .await
            .scenes()
            .values()
            .filter(|scene| holds_widget(scene, uid))
            .count()
    }

    /// Takes the widget `uid` off every scene and returns how many scenes that touched.
    /// A fullscreen scene of it goes, a combined one loses its instances and goes only once empty.
    pub(crate) async fn remove_widget_everywhere(
        &self,
        uid: Uuid,
    ) -> Result<usize, SceneEditError> {
        let affected: Vec<scene::SceneId> = self
            .config_handle
            .read()
            .await
            .scenes()
            .values()
            .filter(|scene| holds_widget(scene, uid))
            .map(|scene| scene.id)
            .collect();
        for scene_id in &affected {
            self.wait_for_preview_release(*scene_id).await;
        }

        let _edit = self
            .coordinator
            .begin_scene_edit()
            .await
            .map_err(|_| SceneEditError::Busy)?;
        let preview = self.preview_scene_id.lock().await;
        let mut stops = Vec::new();
        let touched = {
            let mut config = self.config_handle.write().await;
            let affected: Vec<scene::SceneId> = config
                .scenes()
                .values()
                .filter(|scene| holds_widget(scene, uid))
                .map(|scene| scene.id)
                .collect();
            if affected.is_empty() {
                return Ok(0);
            }
            if affected.iter().any(|id| preview.as_ref() == Some(id)) {
                return Err(SceneEditError::Busy);
            }

            let saved = config.scenes().clone();
            let mut removed_scenes = Vec::new();
            let mut removed_instances = Vec::new();
            for scene_id in &affected {
                let scenes = config.scenes_mut();
                let scene = scenes
                    .get_mut(scene_id)
                    .expect("BUG: the scene was listed from this same locked config");
                if scene.kind == scene::SceneKind::Combined {
                    let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut scene.widgets)
                        .into_iter()
                        .partition(|(_, widget)| widget.widget_type_id == uid);
                    scene.widgets = kept.into_iter().collect();
                    removed_instances.extend(gone.into_iter().map(|(id, _)| id));
                    if !scene.widgets.is_empty() {
                        continue;
                    }
                }
                removed_scenes.push(
                    scenes
                        .shift_remove(scene_id)
                        .expect("BUG: the scene was just looked up"),
                );
            }

            if let Err(e) = config.save().await {
                tracing::warn!("Failed to save the scenes: {e}");
                *config.scenes_mut() = saved;
                return Err(SceneEditError::SaveFailed);
            }
            for scene in &removed_scenes {
                stops.push(self.coordinator.enqueue_scene_delete(scene).await);
            }
            for id in removed_instances {
                stops.push(
                    self.coordinator
                        .enqueue_widget_delete(WidgetInstanceKey::new(id.as_uuid()))
                        .await,
                );
            }
            affected.len()
        };
        drop(preview);

        for stop in stops {
            stop.wait().await;
        }
        self.refresh_compositor_scenes().await;
        Ok(touched)
    }

    /// Shows a just-installed widget on a fullscreen scene of its own, with its default params.
    pub(crate) async fn place_installed_widget(
        &self,
        widget_uid: Uuid,
    ) -> Result<String, ConnectError> {
        let intl = intl_from_headers(&http::HeaderMap::new());
        self.insert_fullscreen_scene(&intl, widget_uid, web::WidgetConfig::default())
            .await
    }

    async fn insert_fullscreen_scene(
        &self,
        intl: &Intl,
        widget_uid: Uuid,
        config: web::WidgetConfig,
    ) -> Result<String, ConnectError> {
        let _edit = self.begin_scene_edit(intl).await?;
        let info = self
            .widget_registry
            .get(&widget_uid)
            .ok_or_else(|| widget_not_installed(intl))?;
        let manifest = &info.manifest;

        let platform = PlatformDescriptor::from(&self.capabilities);
        if !self
            .widget_registry
            .supports_viewport(&widget_uid, &platform.fullscreen)
        {
            return Err(widget_lacks_size(intl, widget_uid));
        }

        let params = config.params.into_option().unwrap_or_default();
        let typed_params = validate_widget_params(intl, manifest, &params, ValidateMode::Add)
            .map_err(|violations| bad_request_status(intl, violations))?;
        let requested_bindings = config
            .credential_bindings
            .into_option()
            .unwrap_or_default()
            .bindings;

        let mut scene = scene::Scene::fullscreen(widget_uid, typed_params);
        for widget in scene.widgets.values_mut() {
            stamp_widget_viewport_shape_from_caps(widget, &self.capabilities);
            widget.params_version = Some(manifest.version.clone());
        }
        let scene_id = scene.id.to_string();

        let scene_key = scene.id;

        let registrations;
        {
            let preview = self.preview_scene_id.lock().await;
            let mut config = self.config_handle.write().await;
            Self::require_widget_capacity(intl, &config, *preview, scene.widgets.len())?;
            let accounts = self.secret_store.read().await;
            let typed_bindings = validate_credential_bindings(
                intl,
                manifest,
                &requested_bindings,
                accounts.accounts(),
            )
            .map_err(|violations| bad_request_status(intl, violations))?;
            for widget in scene.widgets.values_mut() {
                widget.credential_bindings = typed_bindings.clone();
            }
            for widget in scene.widgets.values() {
                require_held_files(intl, manifest, &widget.params, None, &self.upload_store)?;
            }
            config.scenes_mut().insert(scene.id, scene);
            Self::save_config(intl, &mut config).await?;
            registrations = self.coordinator.enqueue_configured_scene_registrations(
                &config,
                accounts.accounts(),
                scene_key,
            );
        }

        for registration in registrations {
            self.coordinator
                .finish_widget_registration(&self.config_handle, scene_key, registration)
                .await;
        }
        self.refresh_compositor_scenes().await;
        Ok(scene_id)
    }

    /// Returns once `scene_id` is not being previewed, or after [`PREVIEW_RELEASE_WAIT`].
    /// Holds no lock while waiting, as the release itself needs `preview_scene_id`.
    async fn wait_for_preview_release(&self, scene_id: scene::SceneId) {
        let wait = async {
            loop {
                // Hears `notify_waiters` from creation, so a release during the check still wakes it.
                let released = self.preview_released.notified();
                if self.preview_scene_id.lock().await.as_ref() != Some(&scene_id) {
                    return;
                }
                released.await;
            }
        };
        // The caller re-checks under its locks, so running out of time needs no handling here.
        let _ = time::timeout(PREVIEW_RELEASE_WAIT, wait).await;
    }

    /// Hold a package reload off this edit, or refuse the edit once a gate
    /// has held the scenes past `SCENE_EDIT_WAIT`.
    async fn begin_scene_edit(&self, intl: &Intl) -> Result<RwLockReadGuard<'_, ()>, ConnectError> {
        self.coordinator.begin_scene_edit().await.map_err(|_| {
            ConnectError::unavailable(format_message!(
                intl,
                default_message: "The widgets are being set up. Try again in a moment.",
                description: "Error when changing widgets or scenes while widget packages reload",
            ))
        })
    }

    /// Refresh the compositor's scene state from current config. With no
    /// preview held this pushes the full cycling list; while a preview is
    /// active it instead pins that single scene so cycling and drag stay off.
    async fn refresh_compositor_scenes(&self) {
        let preview_id = *self.preview_scene_id.lock().await;
        let config = self.config_handle.read().await;
        if let Some(preview_id) = preview_id
            && let Some(scene) = config.scenes().get(&preview_id)
        {
            // A held preview pins exactly one scene so automatic cycling and
            // manual drag cannot move off the scene being edited. Other edits
            // are picked up by the full refresh when the preview ends.
            self.coordinator.pin_preview_scene(scene);
            return;
        }
        self.coordinator.refresh_scene_cycling(config.scenes());
    }

    /// Save config, returning a gRPC-friendly error on failure.
    async fn save_config(intl: &Intl, config: &mut ConfigHandle) -> Result<(), ConnectError> {
        config.save().await.map_err(|e| {
            tracing::warn!("Failed to save the scenes: {e}");
            ConnectError::internal(format_message!(
                intl,
                default_message: "Failed to save the widgets!",
                description: "Error when the device could not store a change to its widgets and scenes",
            ))
        })
    }

    fn running_widget_count(
        config: &ConfigHandle,
        preview_scene_id: Option<scene::SceneId>,
    ) -> usize {
        let preview_widget_count = preview_scene_id
            .and_then(|id| config.scenes().get(&id))
            .filter(|scene| !scene.enabled) // Enabled previews are already included in active_widget_count().
            .map_or(0, |scene| scene.widgets.len());
        config.active_widget_count() + preview_widget_count
    }

    fn require_widget_capacity(
        intl: &Intl,
        config: &ConfigHandle,
        preview_scene_id: Option<scene::SceneId>,
        additional_widgets: usize,
    ) -> Result<(), ConnectError> {
        let running_widget_count = Self::running_widget_count(config, preview_scene_id);
        if fits_running_widgets(running_widget_count, additional_widgets) {
            return Ok(());
        }

        tracing::warn!(
            "Running widget limit: {running_widget_count} running, {additional_widgets} more asked for, maximum {MAX_RUNNING_WIDGETS}",
        );
        Err(ConnectError::resource_exhausted(format_message!(
            intl,
            default_message: "Too many widgets are running. The limit is {max}.",
            description: "Error when enabling more widgets than the device runs at once; max is a whole number",
            values: {
                max: u64::try_from(MAX_RUNNING_WIDGETS)
                    .expect("BUG: running widget limit fits in u64"),
            },
        )))
    }

    fn running_widget_capacity(
        config: &ConfigHandle,
        preview_scene_id: Option<scene::SceneId>,
    ) -> (u32, u32) {
        (
            u32::try_from(Self::running_widget_count(config, preview_scene_id))
                .expect("BUG: running widget count fits in u32"),
            u32::try_from(MAX_RUNNING_WIDGETS).expect("BUG: running widget limit fits in u32"),
        )
    }

    fn validate_widget_update(
        &self,
        intl: &Intl,
        scene: &scene::Scene,
        widget_id: scene::WidgetId,
        parsed: ParsedUpdateWidgetShape,
        accounts: &IndexMap<AccountId, Account>,
    ) -> Result<ValidatedWidgetUpdate, ConnectError> {
        let existing = scene
            .widgets
            .get(&widget_id)
            .ok_or_else(|| widget_not_found(intl, widget_id))?;
        let info = self
            .widget_registry
            .get(&existing.widget_type_id)
            .ok_or_else(|| widget_not_installed(intl))?;
        let platform = PlatformDescriptor::from(&self.capabilities);
        let Some(descriptor) = platform.descriptor_for_placement(&parsed.placement) else {
            return Err(size_not_supported(intl));
        };
        if !self
            .widget_registry
            .supports_viewport(&existing.widget_type_id, &descriptor)
        {
            return Err(widget_lacks_size(intl, existing.widget_type_id));
        }

        let typed_params = match parsed.params {
            None => existing.params.clone(),
            Some(params) => {
                validate_widget_params(intl, &info.manifest, &params, ValidateMode::Update)
                    .map_err(|violations| bad_request_status(intl, violations))?
            }
        };
        let typed_bindings = match parsed.credential_bindings {
            None => existing.credential_bindings.clone(),
            Some(requested) => {
                validate_credential_bindings(intl, &info.manifest, &requested.bindings, accounts)
                    .map_err(|violations| bad_request_status(intl, violations))?
            }
        };
        let params_changed = existing.params != typed_params;
        let mut widget = scene::Widget {
            id: widget_id,
            position: parsed.position,
            placement: parsed.placement,
            widget_type_id: existing.widget_type_id,
            viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
            params: typed_params,
            params_version: if params_changed {
                Some(info.manifest.version.clone())
            } else {
                existing.params_version.clone()
            },
            credential_bindings: typed_bindings,
        };
        stamp_widget_viewport_shape_from_caps(&mut widget, &self.capabilities);
        validate_widget_placement(intl, scene, &widget, Some(widget_id))?;
        require_held_files(
            intl,
            &info.manifest,
            &widget.params,
            Some(&existing.params),
            &self.upload_store,
        )?;

        Ok(ValidatedWidgetUpdate {
            placement_changed: existing.placement != widget.placement,
            params_changed,
            widget,
        })
    }

    async fn update_widget_transaction(
        self,
        intl: Arc<Intl>,
        parsed: ParsedUpdateWidgetShape,
    ) -> ServiceResult<Empty> {
        let _edit = self.begin_scene_edit(&intl).await?;
        let scene_id_key = scene::SceneId::from(parsed.scene_id);
        let widget_id_key = scene::WidgetId::from(parsed.widget_id);
        let completion = {
            let preview = self.preview_scene_id.lock().await;
            let mut config = self.config_handle.write().await;
            let accounts = self.secret_store.read().await;
            let scene = config
                .edit_scene(&scene_id_key)
                .ok_or_else(|| scene_not_found(&intl, scene_id_key))?;

            reject_update_widget_in_fullscreen(
                &intl,
                &scene.get().kind,
                &parsed.proto_position,
                &parsed.placement,
            )?;
            if scene.get().kind == scene::SceneKind::Combined {
                reject_combined_when_no_slot_grid(&intl, &self.capabilities)?;
            }

            let ValidatedWidgetUpdate {
                widget,
                placement_changed,
                params_changed,
            } = self.validate_widget_update(
                &intl,
                scene.get(),
                widget_id_key,
                parsed,
                accounts.accounts(),
            )?;
            let showing = scene.get().enabled || *preview == Some(scene_id_key);
            if let Some(replaced) = scene.into_mut().widgets.insert(widget.id, widget.clone()) {
                self.upload_store
                    .restart_dropped(&replaced.params, &widget.params);
            }
            Self::save_config(&intl, &mut config).await?;

            let replacement = if showing && placement_changed {
                Some(
                    self.coordinator
                        .enqueue_widget_replacement(WidgetInstanceKey::new(widget.id.as_uuid()))
                        .await,
                )
            } else {
                None
            };
            let registration = if placement_changed {
                self.coordinator.enqueue_configured_widget_registration(
                    &config,
                    accounts.accounts(),
                    scene_id_key,
                    widget_id_key,
                )
            } else {
                None
            };
            let mut response_error = None;
            let retry_params = if replacement.is_none() && params_changed {
                match self.coordinator.update_widget_params(&widget) {
                    Ok(()) => true,
                    Err(error) => {
                        response_error = Some(live_params_status(&intl, &error));
                        false
                    }
                }
            } else {
                false
            };
            PendingWidgetUpdateCompletion {
                scene_id: scene_id_key,
                widget_id: widget_id_key,
                replacement,
                registration,
                retry_params,
                response_error,
            }
        };

        self.finish_widget_update(completion).await
    }

    async fn finish_widget_update(
        &self,
        completion: PendingWidgetUpdateCompletion,
    ) -> ServiceResult<Empty> {
        let retry = completion.retry_params;
        if let Some(cutoff) = completion.replacement {
            cutoff.wait().await;
        }
        if let Some(registration) = completion.registration {
            self.coordinator
                .finish_widget_registration(&self.config_handle, completion.scene_id, registration)
                .await;
        }
        if retry {
            self.coordinator
                .retry_pending_widget(&completion.widget_id.to_string())
                .await;
        }
        self.refresh_compositor_scenes().await;

        completion
            .response_error
            .map_or_else(|| Response::ok(Empty::default()), Err)
    }
}

fn params_to_field_values(
    params: &BTreeMap<bmc_widget_manifest::ParamKey, bmc_widget_manifest::ParamValue>,
) -> web::FieldValues {
    web::FieldValues {
        fields: params
            .iter()
            .map(|(k, v)| (k.as_str().to_owned(), param_value_to_wire(v)))
            .collect(),
    }
}

fn param_value_to_wire(v: &bmc_widget_manifest::ParamValue) -> web::FieldValue {
    use bmc_widget_manifest::ParamValue as PV;
    use web::field_value::Kind as VK;
    let arm = match v {
        PV::Null => VK::NullValue(Empty::default()),
        PV::Boolean(b) => VK::BooleanValue(*b),
        PV::Integer(i) => VK::IntegerValue(*i),
        PV::Double(d) => VK::DoubleValue(*d),
        PV::String(s) => VK::StringValue(s.clone()),
        PV::List(items) => VK::ListValue(web::FieldValueList {
            items: items.iter().map(param_value_to_wire).collect(),
        }),
        PV::Object(fields) => VK::ObjectValue(params_to_field_values(fields)),
    };
    web::FieldValue { kind: Some(arm) }
}

pub(crate) fn param_definition_to_proto(
    key: &str,
    def: &ParamDefinition,
) -> web::ManifestParamDefinition {
    use web::manifest_param_definition::Kind as PK;
    let kind = match &def.kind {
        ParamKind::String(p) => PK::ParamString(string_param_to_proto(p)),
        ParamKind::Double(p) => PK::ParamDouble(double_param_to_proto(p)),
        ParamKind::Integer(p) => PK::ParamInteger(integer_param_to_proto(p)),
        ParamKind::Boolean(p) => PK::ParamBoolean(boolean_param_to_proto(p)),
        ParamKind::Timezone(p) => PK::ParamTimezone(timezone_param_to_proto(p)),
        ParamKind::File(p) => PK::ParamFile(file_param_to_proto(*p)),
        ParamKind::Array(p) => PK::ParamArray(array_param_to_proto(p)),
    };
    web::ManifestParamDefinition {
        key: key.to_owned(),
        name: def.name.clone(),
        description: def.description.clone(),
        is_optional: def.is_optional,
        kind: Some(kind),
    }
}

/// A credential field travels as a scalar param, so one form renders both.
pub(crate) fn scalar_field_to_proto(
    key: &str,
    field: &ScalarField,
) -> web::ManifestParamDefinition {
    use web::manifest_param_definition::Kind as PK;
    let kind = match &field.kind {
        ScalarKind::String(p) => PK::ParamString(string_param_to_proto(p)),
        ScalarKind::Double(p) => PK::ParamDouble(double_param_to_proto(p)),
        ScalarKind::Integer(p) => PK::ParamInteger(integer_param_to_proto(p)),
        ScalarKind::Boolean(p) => PK::ParamBoolean(boolean_param_to_proto(p)),
        ScalarKind::Timezone(p) => PK::ParamTimezone(timezone_param_to_proto(p)),
        ScalarKind::File(p) => PK::ParamFile(file_param_to_proto(*p)),
    };
    web::ManifestParamDefinition {
        key: key.to_owned(),
        name: field.name.clone(),
        description: field.description.clone(),
        is_optional: field.is_optional,
        kind: Some(kind),
    }
}

fn array_param_to_proto(
    ArrayParam {
        items,
        min_items,
        max_items,
        default_value,
    }: &ArrayParam,
) -> web::ParamArray {
    use web::array_item_kind::Kind as IK;
    let kind = match items {
        ListItems::Scalar { kind, .. } => match kind {
            ScalarKind::String(p) => IK::ParamString(string_param_to_proto(p)),
            ScalarKind::Double(p) => IK::ParamDouble(double_param_to_proto(p)),
            ScalarKind::Integer(p) => IK::ParamInteger(integer_param_to_proto(p)),
            ScalarKind::Boolean(p) => IK::ParamBoolean(boolean_param_to_proto(p)),
            ScalarKind::Timezone(p) => IK::ParamTimezone(timezone_param_to_proto(p)),
            ScalarKind::File(p) => IK::ParamFile(file_param_to_proto(*p)),
        },
        ListItems::Object { object, .. } => IK::ParamObject(object_param_to_proto(object)),
    };
    let item_count = |n: usize| {
        u32::try_from(n).expect("BUG: manifest validation caps item counts at MAX_ARRAY_ITEMS")
    };
    web::ParamArray {
        items: web::ArrayItemKind { kind: Some(kind) }.into(),
        min_items: item_count(*min_items),
        max_items: item_count(*max_items),
        default_value: default_value.iter().map(param_value_to_wire).collect(),
        unique_items: unique_items_to_proto(items),
    }
}

fn unique_items_to_proto(items: &ListItems) -> Option<web::param_array::UniqueItems> {
    use web::param_array::UniqueItems as U;
    match items {
        ListItems::Scalar { unique: false, .. }
        | ListItems::Object {
            unique: RowUniqueness::Off,
            ..
        } => None,
        ListItems::Scalar { unique: true, .. }
        | ListItems::Object {
            unique: RowUniqueness::Whole,
            ..
        } => Some(U::Whole(Empty::default())),
        ListItems::Object {
            unique: RowUniqueness::By(keys),
            ..
        } => Some(U::By(web::UniqueKeys {
            keys: keys.iter().map(|key| key.as_str().to_owned()).collect(),
        })),
    }
}

fn object_param_to_proto(ObjectParam { fields }: &ObjectParam) -> web::ParamObject {
    use web::object_field_definition::Kind as FK;
    web::ParamObject {
        fields: fields
            .iter()
            .map(|(key, field)| web::ObjectFieldDefinition {
                key: key.as_str().to_owned(),
                name: field.name.clone(),
                description: field.description.clone(),
                is_optional: field.is_optional,
                kind: Some(match &field.kind {
                    ScalarKind::String(p) => FK::ParamString(string_param_to_proto(p)),
                    ScalarKind::Double(p) => FK::ParamDouble(double_param_to_proto(p)),
                    ScalarKind::Integer(p) => FK::ParamInteger(integer_param_to_proto(p)),
                    ScalarKind::Boolean(p) => FK::ParamBoolean(boolean_param_to_proto(p)),
                    ScalarKind::Timezone(p) => FK::ParamTimezone(timezone_param_to_proto(p)),
                    ScalarKind::File(p) => FK::ParamFile(file_param_to_proto(*p)),
                }),
            })
            .collect(),
    }
}

fn string_param_to_proto(
    StringParam {
        format,
        min_length,
        max_length,
        enum_values,
        enum_control,
        default_value,
        placeholder,
    }: &StringParam,
) -> web::ParamString {
    let char_count = |n: usize| {
        u32::try_from(n).expect("BUG: manifest validation caps lengths at MAX_PARAM_STRING_LENGTH")
    };
    web::ParamString {
        format: format.map(|format| string_format_to_proto(format).into()),
        min_length: min_length.map(char_count),
        max_length: max_length.map(char_count),
        enum_values: enum_values
            .iter()
            .map(|o| web::StringOption {
                value: o.value.clone(),
                label: o.label.clone(),
            })
            .collect(),
        enum_control: Some(enum_control_to_proto(*enum_control).into()),
        default_value: default_value.clone(),
        placeholder: placeholder.clone(),
    }
}

fn double_param_to_proto(
    DoubleParam {
        min,
        max,
        step,
        unit,
        enum_values,
        enum_control,
        default_value,
        placeholder,
    }: &DoubleParam,
) -> web::ParamDouble {
    web::ParamDouble {
        min: *min,
        max: *max,
        step: *step,
        unit: unit.clone(),
        enum_values: enum_values
            .iter()
            .map(|o| web::DoubleOption {
                value: o.value,
                label: o.label.clone(),
            })
            .collect(),
        enum_control: Some(enum_control_to_proto(*enum_control).into()),
        default_value: *default_value,
        placeholder: placeholder.clone(),
    }
}

fn integer_param_to_proto(
    IntegerParam {
        min,
        max,
        step,
        unit,
        enum_values,
        enum_control,
        default_value,
        placeholder,
    }: &IntegerParam,
) -> web::ParamInteger {
    web::ParamInteger {
        min: *min,
        max: *max,
        step: *step,
        unit: unit.clone(),
        enum_values: enum_values
            .iter()
            .map(|o| web::IntegerOption {
                value: o.value,
                label: o.label.clone(),
            })
            .collect(),
        enum_control: Some(enum_control_to_proto(*enum_control).into()),
        default_value: *default_value,
        placeholder: placeholder.clone(),
    }
}

fn boolean_param_to_proto(BooleanParam { default_value }: &BooleanParam) -> web::ParamBoolean {
    web::ParamBoolean {
        default_value: *default_value,
    }
}

fn file_param_to_proto(FileParam { format }: FileParam) -> web::ParamFile {
    web::ParamFile {
        format: match format {
            FileFormat::Image => web::FileFormat::Image,
        }
        .into(),
    }
}

fn timezone_param_to_proto(
    TimezoneParam {
        default_value,
        placeholder,
    }: &TimezoneParam,
) -> web::ParamTimezone {
    web::ParamTimezone {
        default_value: default_value.clone(),
        placeholder: placeholder.clone(),
    }
}

fn string_format_to_proto(f: bmc_widget_manifest::StringFormat) -> web::StringFormat {
    use bmc_widget_manifest::StringFormat as F;
    match f {
        F::Date => web::StringFormat::Date,
        F::Time => web::StringFormat::Time,
        F::Email => web::StringFormat::Email,
        F::Uri => web::StringFormat::Uri,
        F::Password => web::StringFormat::Password,
    }
}

fn enum_control_to_proto(c: EnumControl) -> web::EnumControl {
    match c {
        EnumControl::Dropdown => web::EnumControl::Dropdown,
        EnumControl::Radio => web::EnumControl::Radio,
    }
}

pub(crate) fn category_to_proto(c: bmc_widget_manifest::WidgetCategory) -> web::WidgetCategory {
    use bmc_widget_manifest::WidgetCategory as C;
    match c {
        C::Mining => web::WidgetCategory::Mining,
        C::Clock => web::WidgetCategory::Clock,
        C::Weather => web::WidgetCategory::Weather,
        C::Calendar => web::WidgetCategory::Calendar,
        C::Space => web::WidgetCategory::Space,
        C::Knowledge => web::WidgetCategory::Knowledge,
        C::Sports => web::WidgetCategory::Sports,
        C::Utility => web::WidgetCategory::Utility,
        C::Media => web::WidgetCategory::Media,
        C::Finance => web::WidgetCategory::Finance,
        C::Misc => web::WidgetCategory::Misc,
    }
}

fn widget_info_to_proto(
    info: &crate::widget::WidgetInfo,
    platform: &PlatformDescriptor,
) -> web::WidgetManifest {
    let manifest = &info.manifest;
    web::WidgetManifest {
        uid: manifest.uid.to_string(),
        name: manifest.name.clone(),
        subname: manifest.subname.clone(),
        description: manifest.description.clone(),
        config_help: manifest.config_help.clone(),
        version: manifest.version.to_string(),
        supported_sizes: supported_sizes_for_constraints(platform, &manifest.supported_viewports)
            .into_iter()
            .map(Into::into)
            .collect(),
        params: manifest
            .params
            .iter()
            .map(|(key, param)| param_definition_to_proto(key.as_str(), param))
            .collect(),
        credentials: manifest
            .credentials
            .iter()
            .map(|(key, slot)| web::CredentialSlotDefinition {
                key: key.as_str().to_owned(),
                type_id: slot.type_id.clone(),
                label: slot.label.clone(),
                description: slot.description.clone(),
                required: slot.required,
            })
            .collect(),
        // BMC icon endpoint when an icon exists; absent → FE fallback glyph.
        icon_url: info
            .icon_path
            .as_ref()
            .map(|_| format!("/widgets/{}/icon", manifest.uid)),
        category: category_to_proto(manifest.category).into(),
    }
}

/// Rejects widgets that either fall outside the display grid or collide with
/// another widget in the same scene. `exclude_id` is set to the widget's own
/// id when validating an update so it doesn't report overlapping with itself.
fn validate_widget_placement(
    intl: &Intl,
    scene: &scene::Scene,
    widget: &scene::Widget,
    exclude_id: Option<scene::WidgetId>,
) -> Result<(), ConnectError> {
    if !widget.in_bounds() {
        tracing::warn!(
            "Widget at ({},{}) size {:?} is out of grid bounds",
            widget.position.row,
            widget.position.col,
            widget.placement,
        );
        return Err(ConnectError::invalid_argument(format_message!(
            intl,
            default_message: "The widget does not fit in that slot.",
            description: "Error when placing a widget in a combined scene past the screen's edge",
        )));
    }

    let overlaps = scene
        .widgets
        .iter()
        .any(|(id, existing)| exclude_id != Some(*id) && existing.overlaps(widget));
    if overlaps {
        return Err(ConnectError::invalid_argument(format_message!(
            intl,
            default_message: "Another widget is already in that slot.",
            description: "Error when placing a widget in a combined scene over another one",
        )));
    }

    Ok(())
}

fn reject_remove_widget_in_fullscreen(
    intl: &Intl,
    kind: &scene::SceneKind,
) -> Result<(), ConnectError> {
    if *kind == scene::SceneKind::Fullscreen {
        return Err(ConnectError::failed_precondition(format_message!(
            intl,
            default_message: "A full screen widget cannot be removed from its scene.",
            description: "Error when removing the only widget of a full screen scene",
        )));
    }
    Ok(())
}

fn reject_update_widget_in_fullscreen(
    intl: &Intl,
    kind: &scene::SceneKind,
    new_position: &web::WidgetPosition,
    new_placement: &scene::WidgetPlacement,
) -> Result<(), ConnectError> {
    if *kind != scene::SceneKind::Fullscreen {
        return Ok(());
    }
    if new_position.row != 0 || new_position.col != 0 {
        return Err(ConnectError::failed_precondition(format_message!(
            intl,
            default_message: "A full screen widget cannot be moved.",
            description: "Error when changing the position of a full screen scene's widget",
        )));
    }
    if *new_placement != scene::WidgetPlacement::Fullscreen {
        return Err(ConnectError::failed_precondition(format_message!(
            intl,
            default_message: "A full screen widget cannot be resized.",
            description: "Error when changing the size of a full screen scene's widget",
        )));
    }
    Ok(())
}

pub(crate) enum ValidateMode {
    Add,
    Update,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "enum is cheap; by-value keeps call-site ergonomic"
)]
/// Validate `FieldValues` against the manifest and project them onto
/// a typed `BTreeMap<ParamKey, ParamValue>`. On `Add`, manifest keys missing
/// from `params` are seeded with the manifest's default (or `Null` for
/// optional params without a default). On `Update`, missing keys are
/// reported as violations. Unknown override keys are also reported.
pub(crate) fn validate_widget_params(
    intl: &Intl,
    manifest: &bmc_widget_manifest::Manifest,
    params: &web::FieldValues,
    mode: ValidateMode,
) -> Result<BTreeMap<bmc_widget_manifest::ParamKey, bmc_widget_manifest::ParamValue>, FieldViolations>
{
    let values = params
        .fields
        .iter()
        .map(|(key, value)| (key.clone(), decode_wire_value(value)))
        .collect();
    let missing = match mode {
        ValidateMode::Add => MissingValues::Default,
        ValidateMode::Update => MissingValues::Reject,
    };
    bmc_field_schema::validate_values(&manifest.params, &values, missing).map_err(|violations| {
        let mut field_violations = FieldViolations::new();
        for v in violations {
            field_violations.push(
                format!("params{}", v.path),
                violation_message(intl, &v.kind),
            );
        }
        field_violations
    })
}

/// `unreadable` sitting `step` deeper below the value being decoded.
fn under(unreadable: UnreadableValue, step: &str) -> UnreadableValue {
    match unreadable {
        UnreadableValue::KindUnset { at } => UnreadableValue::KindUnset {
            at: format!("{step}{at}"),
        },
        UnreadableValue::InvalidFieldKey { at, key } => UnreadableValue::InvalidFieldKey {
            at: format!("{step}{at}"),
            key,
        },
        conversion @ UnreadableValue::Conversion(_) => conversion,
    }
}

/// A nested value that cannot be read fails the whole value,
/// and the error names where it sits.
fn decode_wire_value(
    value: &web::FieldValue,
) -> Result<bmc_widget_manifest::ParamValue, UnreadableValue> {
    use bmc_widget_manifest::ParamValue as PV;
    use web::field_value::Kind as VK;
    match &value.kind {
        None => Err(UnreadableValue::KindUnset { at: String::new() }),
        Some(VK::NullValue(_)) => Ok(PV::Null),
        Some(VK::BooleanValue(b)) => Ok(PV::Boolean(*b)),
        Some(VK::IntegerValue(i)) => Ok(PV::Integer(*i)),
        Some(VK::DoubleValue(d)) => Ok(PV::Double(*d)),
        Some(VK::StringValue(s)) => Ok(PV::String(s.clone())),
        Some(VK::ListValue(list)) => list
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| decode_wire_value(item).map_err(|e| under(e, &format!("[{i}]"))))
            .collect::<Result<_, _>>()
            .map(PV::List),
        Some(VK::ObjectValue(values)) => values
            .fields
            .iter()
            .map(|(key, value)| {
                let field = bmc_widget_manifest::ParamKey::try_new(key.clone()).map_err(|key| {
                    UnreadableValue::InvalidFieldKey {
                        at: String::new(),
                        key: key.clone(),
                    }
                })?;
                let value =
                    decode_wire_value(value).map_err(|e| under(e, &format!("[{key:?}]")))?;
                Ok((field, value))
            })
            .collect::<Result<_, _>>()
            .map(PV::Object),
    }
}

/// Validate a binding set against the manifest's slots and the stored accounts,
/// projecting it onto a typed map. A required slot left unbound is *not* a violation:
/// an operator may save a widget before creating the account it needs.
///
/// Callers read `accounts` under the config write lock that also inserts the result:
/// a removal slipping between check and insert would persist a binding
/// with no account behind it, the state the delete cascade exists to prevent.
pub(crate) fn validate_credential_bindings<S: std::hash::BuildHasher>(
    intl: &Intl,
    manifest: &bmc_widget_manifest::Manifest,
    bindings: &HashMap<String, String, S>,
    accounts: &IndexMap<AccountId, Account>,
) -> Result<BTreeMap<CredentialKey, AccountId>, FieldViolations> {
    let mut violations = FieldViolations::new();
    let mut typed = BTreeMap::new();

    for (key, slot) in &manifest.credentials {
        // The picker's "— None —" sends an empty id rather than dropping the key.
        let Some(raw) = bindings.get(key.as_str()).filter(|id| !id.is_empty()) else {
            continue;
        };
        let path = format!("credential_bindings[{:?}]", key.as_str());
        match AccountId::from_str(raw)
            .ok()
            .and_then(|id| accounts.get_key_value(&id))
        {
            None => violations.push(
                path,
                format_message!(
                    intl,
                    default_message: "Account not found!",
                    description: "Error under a widget's account picker when the chosen account is gone",
                ),
            ),
            Some((_, account)) if account.type_id != slot.type_id => {
                violations.push(
                    path,
                    format_message!(
                        intl,
                        default_message: "This account is of a different type!",
                        description: "Error under a widget's account picker when the account does not fit the widget",
                    ),
                );
            }
            Some((id, _)) => {
                typed.insert(key.clone(), id.clone());
            }
        }
    }

    for key in bindings.keys() {
        if !manifest.credentials.contains_key(key.as_str()) {
            violations.push(
                format!("credential_bindings[{key:?}]"),
                format_message!(
                    intl,
                    default_message: "This widget does not use this account!",
                    description: "Error for an account given to a widget that has no use for it",
                ),
            );
        }
    }

    if violations.is_empty() {
        Ok(typed)
    } else {
        Err(violations)
    }
}

fn scene_widget_to_proto(
    widget: &scene::Widget,
    accounts: &IndexMap<AccountId, Account>,
) -> web::Widget {
    web::Widget {
        id: widget.id.to_string(),
        position: web::WidgetPosition {
            row: u32::from(widget.position.row),
            col: u32::from(widget.position.col),
        }
        .into(),
        size: web::WidgetSize::try_from(&widget.placement)
            .unwrap_or(web::WidgetSize::Unspecified)
            .into(),
        config: web::WidgetConfig {
            widget_uid: widget.widget_type_id.to_string(),
            params: params_to_field_values(&widget.params).into(),
            credential_bindings: web::CredentialBindings {
                bindings: credential::effective_bindings(&widget.credential_bindings, accounts)
                    .map(|(key, account)| (key.as_str().to_owned(), account.id.to_string()))
                    .collect(),
            }
            .into(),
        }
        .into(),
    }
}

fn scene_to_proto(scene: &scene::Scene, accounts: &IndexMap<AccountId, Account>) -> web::Scene {
    let widgets: Vec<web::Widget> = scene
        .widgets
        .values()
        .map(|widget| scene_widget_to_proto(widget, accounts))
        .collect();

    let kind = match scene.kind {
        scene::SceneKind::Fullscreen => web::scene::Kind::Fullscreen(web::scene::Fullscreen {
            widget: widgets.into_iter().next().into(),
        }),
        scene::SceneKind::Combined => web::scene::Kind::Combined(web::scene::Combined { widgets }),
    };

    web::Scene {
        id: scene.id.to_string(),
        enabled: scene.enabled,
        cycle_duration_sec: scene.cycle_duration.map(|d| {
            #[expect(clippy::cast_possible_truncation)]
            let secs = d.as_secs() as u32;
            secs
        }),
        kind: Some(kind),
    }
}

/// Holds a scene preview open; dropping it, as the preview stream does when the client
/// goes away, restores the LEDs and scene cycling, then releases the preview slot.
struct PreviewGuard {
    coordinator: Arc<Coordinator>,
    config_handle: Arc<RwLock<ConfigHandle>>,
    preview_scene_id: Arc<Mutex<Option<scene::SceneId>>>,
    preview_released: Arc<Notify>,
    led_coordinator: LedCoordinatorHandle,
}

impl Drop for PreviewGuard {
    fn drop(&mut self) {
        self.led_coordinator.publish(Layer::Preview, None);
        let coordinator = Arc::clone(&self.coordinator);
        let config_handle = Arc::clone(&self.config_handle);
        let preview_scene_id = Arc::clone(&self.preview_scene_id);
        let preview_released = Arc::clone(&self.preview_released);
        tokio::spawn(async move {
            let mut preview = preview_scene_id.lock().await;
            let stop = {
                let config = config_handle.read().await;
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
            let config = config_handle.read().await;
            coordinator.refresh_scene_cycling(config.scenes());
            // Release after restoration so a successor cannot pin before it.
            preview.take();
            preview_released.notify_waiters();
        });
    }
}

fn parse_scene_cycling_transition(
    intl: &Intl,
    value: EnumValue<web::SceneCyclingTransition>,
) -> Result<SceneCyclingTransition, ConnectError> {
    match value {
        EnumValue::Known(web::SceneCyclingTransition::Slide) => Ok(SceneCyclingTransition::Slide),
        EnumValue::Known(web::SceneCyclingTransition::Fade) => Ok(SceneCyclingTransition::Fade),
        EnumValue::Known(web::SceneCyclingTransition::None) => Ok(SceneCyclingTransition::None),
        EnumValue::Known(web::SceneCyclingTransition::Unspecified) => {
            Err(ConnectError::invalid_argument(format_message!(
                intl,
                default_message: "Choose a transition effect",
                description: "Error when saving widget cycling with no transition between widgets",
            )))
        }
        EnumValue::Unknown(value) => {
            tracing::warn!("Unknown scene cycling transition {value}");
            Err(ConnectError::invalid_argument(format_message!(
                intl,
                default_message: "This device does not support that transition effect.",
                description: "Error when saving widget cycling with a transition this firmware does not know",
            )))
        }
    }
}

impl GrpcSceneManagementService for SceneManagementService {
    async fn get_available_widgets(
        &self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<web::GetAvailableWidgetsResponse> {
        let platform = PlatformDescriptor::from(&self.capabilities);
        let available = self.widget_registry.list();
        let widgets = available
            .iter()
            .map(|info| widget_info_to_proto(info, &platform))
            .collect();

        Response::ok(web::GetAvailableWidgetsResponse { widgets })
    }

    async fn get_widget_manifest(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, StringValue>,
    ) -> ServiceResult<web::WidgetManifest> {
        let intl = intl(&ctx);
        let uid =
            Uuid::parse_str(request.value).map_err(|_| invalid_widget_id(&intl, request.value))?;

        let info = self
            .widget_registry
            .get(&uid)
            .ok_or_else(|| widget_not_found(&intl, uid))?;

        let platform = PlatformDescriptor::from(&self.capabilities);
        Response::ok(widget_info_to_proto(&info, &platform))
    }

    // ── Scene read RPCs (from config) ──────────────────────────────────

    async fn get_scenes(
        &self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<web::GetScenesResponse> {
        let preview = self.preview_scene_id.lock().await;
        let config = self.config_handle.read().await;
        let preview_scene_id = *preview;
        drop(preview);
        let store = self.secret_store.read().await;
        let scenes = config
            .scenes()
            .values()
            .map(|scene| scene_to_proto(scene, store.accounts()))
            .collect();
        let (running_widget_count, max_running_widget_count) =
            Self::running_widget_capacity(&config, preview_scene_id);
        Response::ok(web::GetScenesResponse {
            scenes,
            running_widget_count,
            max_running_widget_count,
        })
    }

    async fn get_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, StringValue>,
    ) -> ServiceResult<web::SceneResponse> {
        let intl = intl(&ctx);
        let id =
            Uuid::parse_str(request.value).map_err(|_| invalid_scene_id(&intl, request.value))?;

        let preview = self.preview_scene_id.lock().await;
        let config = self.config_handle.read().await;
        let preview_scene_id = *preview;
        drop(preview);
        let scene = config
            .scenes()
            .get(&scene::SceneId::from(id))
            .ok_or_else(|| scene_not_found(&intl, id))?;
        let store = self.secret_store.read().await;
        let (running_widget_count, max_running_widget_count) =
            Self::running_widget_capacity(&config, preview_scene_id);
        Response::ok(web::SceneResponse {
            scene: scene_to_proto(scene, store.accounts()).into(),
            running_widget_count,
            max_running_widget_count,
        })
    }

    async fn add_fullscreen_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::AddFullscreenSceneRequest>,
    ) -> ServiceResult<StringValue> {
        let intl = intl(&ctx);
        let ParsedAddFullscreenShape { config, widget_uid } =
            parse_add_fullscreen_shape(&intl, request.to_owned_message())?;
        let scene_id = self
            .insert_fullscreen_scene(&intl, widget_uid, config)
            .await?;
        Response::ok(StringValue {
            value: scene_id,
            ..Default::default()
        })
    }

    async fn add_combined_scene(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<StringValue> {
        let intl = intl(&ctx);
        reject_combined_when_no_slot_grid(&intl, &self.capabilities)?;

        let _edit = self.begin_scene_edit(&intl).await?;
        let scene = scene::Scene {
            id: scene::SceneId::generate(),
            enabled: true,
            cycle_duration: None,
            kind: scene::SceneKind::Combined,
            widgets: indexmap::IndexMap::new(),
        };
        let scene_id = scene.id.to_string();

        {
            let mut config = self.config_handle.write().await;
            config.scenes_mut().insert(scene.id, scene);
            Self::save_config(&intl, &mut config).await?;
        }

        self.refresh_compositor_scenes().await;

        Response::ok(StringValue {
            value: scene_id,
            ..Default::default()
        })
    }

    async fn update_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::UpdateSceneRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let id = Uuid::parse_str(request.id).map_err(|_| invalid_scene_id(&intl, request.id))?;

        let scene_id_key = scene::SceneId::from(id);
        let _edit = self.begin_scene_edit(&intl).await?;
        let (stop, start) = {
            let preview = self.preview_scene_id.lock().await;
            let previewing = *preview == Some(scene_id_key);
            let mut config = self.config_handle.write().await;
            let stored_scene = config
                .scenes()
                .get(&scene_id_key)
                .ok_or_else(|| scene_not_found(&intl, scene_id_key))?;
            if request.enabled && !stored_scene.enabled {
                let additional_widgets = if previewing {
                    // The disabled scene's widgets are already counted by its preview.
                    0
                } else {
                    stored_scene.widgets.len()
                };
                Self::require_widget_capacity(&intl, &config, *preview, additional_widgets)?;
            }
            let scene = config
                .scenes_mut()
                .get_mut(&scene_id_key)
                .expect("BUG: scene existence checked above");

            let cycle_duration = request
                .cycle_duration_sec
                .map(|s| Duration::from_secs(u64::from(s)));
            if cycle_duration.is_some_and(|duration| duration < scene::Scene::MIN_CYCLE_DURATION) {
                return Err(cycle_duration_too_short(&intl));
            }

            let was_enabled = scene.enabled;
            let was_shown = was_enabled || previewing;
            scene.enabled = request.enabled;
            scene.cycle_duration = cycle_duration;
            let is_shown = scene.enabled || previewing;
            let became_enabled = !was_enabled && scene.enabled;
            let scene_to_stop = (was_shown && !is_shown).then(|| scene.clone());

            Self::save_config(&intl, &mut config).await?;
            if let Some(scene) = scene_to_stop {
                (
                    Some(self.coordinator.enqueue_scene_stop(&scene).await),
                    false,
                )
            } else {
                (None, became_enabled)
            }
        };

        if let Some(stop) = stop {
            stop.wait().await;
        } else if start {
            self.coordinator
                .spawn_configured_scene_widgets(&self.config_handle, scene_id_key)
                .await;
        }

        self.refresh_compositor_scenes().await;

        Response::ok(Empty::default())
    }

    async fn move_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::MoveSceneRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let id = Uuid::parse_str(request.id).map_err(|_| invalid_scene_id(&intl, request.id))?;

        let _edit = self.begin_scene_edit(&intl).await?;
        let mut config = self.config_handle.write().await;
        let scene_id = scene::SceneId::from(id);

        let current_idx = config
            .scenes()
            .get_index_of(&scene_id)
            .ok_or_else(|| scene_not_found(&intl, scene_id))?;

        let target_idx = request.index as usize;
        if target_idx >= config.scenes().len() {
            tracing::warn!(
                "Scene index {target_idx} is past the end of {} scenes",
                config.scenes().len()
            );
            return Err(ConnectError::invalid_argument(format_message!(
                intl,
                default_message: "This position is past the end of the list!",
                description: "Error when moving a scene to a position its list does not have",
            )));
        }
        config.scenes_mut().move_index(current_idx, target_idx);

        Self::save_config(&intl, &mut config).await?;
        drop(config);

        self.refresh_compositor_scenes().await;

        Response::ok(Empty::default())
    }

    async fn clone_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, StringValue>,
    ) -> ServiceResult<StringValue> {
        let intl = intl(&ctx);
        let id =
            Uuid::parse_str(request.value).map_err(|_| invalid_scene_id(&intl, request.value))?;

        let _edit = self.begin_scene_edit(&intl).await?;
        let preview = self.preview_scene_id.lock().await;
        let mut config = self.config_handle.write().await;
        let (source_idx, mut cloned) = config
            .scenes()
            .get_full(&scene::SceneId::from(id))
            .map(|(idx, _, scene)| (idx, scene.clone()))
            .ok_or_else(|| scene_not_found(&intl, id))?;
        if cloned.enabled {
            Self::require_widget_capacity(&intl, &config, *preview, cloned.widgets.len())?;
        }

        cloned.id = scene::SceneId::generate();
        // Give each widget a new ID
        let old_widgets = std::mem::take(&mut cloned.widgets);
        for (_, widget) in old_widgets {
            let new_widget = widget.clone_with_new_id();
            cloned.widgets.insert(new_widget.id, new_widget);
        }

        let cloned_id = cloned.id.to_string();
        let cloned_key = cloned.id;
        // Insert right after the source scene
        let scenes = config.scenes_mut();
        scenes.insert(cloned.id, cloned);
        let last_idx = scenes.len() - 1;
        scenes.move_index(last_idx, source_idx + 1);

        Self::save_config(&intl, &mut config).await?;
        let registrations = {
            let accounts = self.secret_store.read().await;
            self.coordinator.enqueue_configured_scene_registrations(
                &config,
                accounts.accounts(),
                cloned_key,
            )
        };
        drop(config);
        drop(preview);

        for registration in registrations {
            self.coordinator
                .finish_widget_registration(&self.config_handle, cloned_key, registration)
                .await;
        }
        self.refresh_compositor_scenes().await;

        Response::ok(StringValue {
            value: cloned_id,
            ..Default::default()
        })
    }

    async fn remove_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, StringValue>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let id =
            Uuid::parse_str(request.value).map_err(|_| invalid_scene_id(&intl, request.value))?;
        let scene_id_key = scene::SceneId::from(id);
        self.wait_for_preview_release(scene_id_key).await;

        let _edit = self.begin_scene_edit(&intl).await?;
        let preview = self.preview_scene_id.lock().await;
        if preview.as_ref() == Some(&scene_id_key) {
            return Err(ConnectError::failed_precondition(format_message!(
                intl,
                default_message: "This scene is being previewed, so it cannot be removed.",
                description: "Error when removing a scene whose settings are open somewhere",
            )));
        }

        let stop = {
            let mut config = self.config_handle.write().await;
            let removed_scene = config
                .scenes_mut()
                .shift_remove(&scene_id_key)
                .ok_or_else(|| scene_not_found(&intl, scene_id_key))?;
            Self::save_config(&intl, &mut config).await?;
            self.coordinator.enqueue_scene_delete(&removed_scene).await
        };
        drop(preview);

        stop.wait().await;
        self.refresh_compositor_scenes().await;

        Response::ok(Empty::default())
    }

    async fn preview_scene(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, StringValue>,
    ) -> ServiceResult<ServiceStream<Empty>> {
        let intl = intl(&ctx);
        let id =
            Uuid::parse_str(request.value).map_err(|_| invalid_scene_id(&intl, request.value))?;
        let scene_id = scene::SceneId::from(id);

        let _edit = self.begin_scene_edit(&intl).await?;
        let scene_was_disabled = {
            let mut preview = self.preview_scene_id.lock().await;
            if preview.is_some() {
                return Err(ConnectError::failed_precondition(format_message!(
                    intl,
                    default_message: "Another scene is already being previewed.",
                    description: "Error when opening a scene's settings while another scene's are open",
                )));
            }

            let config = self.config_handle.read().await;
            let scene = config
                .scenes()
                .get(&scene_id)
                .ok_or_else(|| scene_not_found(&intl, scene_id))?;

            if !scene.enabled {
                Self::require_widget_capacity(&intl, &config, None, scene.widgets.len())?;
            }

            *preview = Some(scene_id);

            !scene.enabled
        };
        let guard = PreviewGuard {
            coordinator: Arc::clone(&self.coordinator),
            config_handle: Arc::clone(&self.config_handle),
            preview_scene_id: Arc::clone(&self.preview_scene_id),
            preview_released: Arc::clone(&self.preview_released),
            led_coordinator: self.led_coordinator.clone(),
        };
        if scene_was_disabled {
            self.coordinator
                .spawn_configured_scene_widgets(&self.config_handle, scene_id)
                .await;
        }
        self.refresh_compositor_scenes().await;
        self.led_coordinator.publish(
            Layer::Preview,
            Some(bmc_led::data::LedScene {
                effect: bmc_led::data::LedEffect::Solid(bmc_led::config::RGB_WHITE),
                period: None,
                duration: None,
            }),
        );

        // Heartbeat every 5s so the client sees a live stream; the guard
        // rides along in the unfold state and drops with the stream.
        let interval = time::interval(Duration::from_secs(5));
        let stream = futures::stream::unfold(
            (guard, IntervalStream::new(interval)),
            |(guard, mut ticks)| async move {
                ticks
                    .next()
                    .await
                    .map(|_| (Ok(Empty::default()), (guard, ticks)))
            },
        );

        Ok(Response::stream(stream))
    }

    async fn remove_widget(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::RemoveWidgetRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let scene_id = Uuid::parse_str(request.scene_id)
            .map_err(|_| invalid_scene_id(&intl, request.scene_id))?;
        let widget_id =
            Uuid::parse_str(request.id).map_err(|_| invalid_widget_id(&intl, request.id))?;

        let _edit = self.begin_scene_edit(&intl).await?;
        let stop = {
            let mut config = self.config_handle.write().await;
            let scene = config
                .scenes_mut()
                .get_mut(&scene::SceneId::from(scene_id))
                .ok_or_else(|| scene_not_found(&intl, scene_id))?;

            reject_remove_widget_in_fullscreen(&intl, &scene.kind)?;
            if scene.kind == scene::SceneKind::Combined {
                reject_combined_when_no_slot_grid(&intl, &self.capabilities)?;
            }

            scene
                .widgets
                .shift_remove(&scene::WidgetId::from(widget_id))
                .ok_or_else(|| widget_not_found(&intl, widget_id))?;

            Self::save_config(&intl, &mut config).await?;
            self.coordinator
                .enqueue_widget_delete(WidgetInstanceKey::new(widget_id))
                .await
        };

        stop.wait().await;
        self.refresh_compositor_scenes().await;

        Response::ok(Empty::default())
    }

    async fn get_scene_cycling(
        &self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<web::GetSceneCyclingResponse> {
        let config = self.config_handle.read().await;
        let cycling = config.scene_cycling();
        Response::ok(web::GetSceneCyclingResponse {
            scene_cycling: web::SceneCycling {
                automatic_cycling_enabled: cycling.automatic_cycling_enabled,
                automatic_cycling_default_duration_sec: u32::try_from(
                    cycling.automatic_cycling_default_duration.as_secs(),
                )
                .unwrap_or(u32::MAX),
                transition: match cycling.transition {
                    SceneCyclingTransition::Slide => web::SceneCyclingTransition::Slide.into(),
                    SceneCyclingTransition::Fade => web::SceneCyclingTransition::Fade.into(),
                    SceneCyclingTransition::None => web::SceneCyclingTransition::None.into(),
                },
            }
            .into(),
        })
    }

    async fn set_scene_cycling(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::SetSceneCyclingRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let cycling = request.scene_cycling.as_option().ok_or_else(|| {
            ConnectError::invalid_argument(format_message!(
                intl,
                default_message: "The widget cycling settings are missing!",
                description: "Error when saving widget cycling with no settings in the request",
            ))
        })?;

        let default_duration =
            Duration::from_secs(u64::from(cycling.automatic_cycling_default_duration_sec));
        if default_duration < scene::Scene::MIN_CYCLE_DURATION {
            return Err(cycle_duration_too_short(&intl));
        }

        let config_to_apply = SceneCycling {
            automatic_cycling_enabled: cycling.automatic_cycling_enabled,
            automatic_cycling_default_duration: default_duration,
            transition: parse_scene_cycling_transition(&intl, cycling.transition)?,
        };

        let _edit = self.begin_scene_edit(&intl).await?;
        let mut config = self.config_handle.write().await;
        config.set_scene_cycling(config_to_apply.clone());
        Self::save_config(&intl, &mut config).await?;
        drop(config);

        if let Err(err) = self
            .coordinator
            .compositor()
            .set_scene_cycling_config(config_to_apply)
        {
            tracing::warn!(error = %err, "failed to apply scene cycling config");
        }

        Response::ok(Empty::default())
    }

    async fn add_widget(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::AddWidgetRequest>,
    ) -> ServiceResult<StringValue> {
        let intl = intl(&ctx);
        let ParsedAddWidgetShape {
            scene_id,
            position,
            placement,
            config_req,
            widget_uid,
        } = parse_add_widget_shape(&intl, request.to_owned_message())?;

        let _edit = self.begin_scene_edit(&intl).await?;
        let info = self
            .widget_registry
            .get(&widget_uid)
            .ok_or_else(|| widget_not_installed(&intl))?;
        let manifest = &info.manifest;

        let platform = PlatformDescriptor::from(&self.capabilities);
        let Some(descriptor) = platform.descriptor_for_placement(&placement) else {
            return Err(size_not_supported(&intl));
        };
        if !self
            .widget_registry
            .supports_viewport(&widget_uid, &descriptor)
        {
            return Err(widget_lacks_size(&intl, widget_uid));
        }

        let params = config_req.params.into_option().unwrap_or_default();
        let typed_params = validate_widget_params(&intl, manifest, &params, ValidateMode::Add)
            .map_err(|violations| bad_request_status(&intl, violations))?;

        let mut widget = scene::Widget::new(widget_uid, typed_params, position, placement);
        stamp_widget_viewport_shape_from_caps(&mut widget, &self.capabilities);
        widget.params_version = Some(manifest.version.clone());
        let widget_id = widget.id.to_string();
        let requested_bindings = config_req
            .credential_bindings
            .into_option()
            .unwrap_or_default()
            .bindings;

        let scene_id_key = scene::SceneId::from(scene_id);

        let registration = {
            let preview = self.preview_scene_id.lock().await;
            let mut config = self.config_handle.write().await;
            let accounts = self.secret_store.read().await;
            widget.credential_bindings = validate_credential_bindings(
                &intl,
                manifest,
                &requested_bindings,
                accounts.accounts(),
            )
            .map_err(|violations| bad_request_status(&intl, violations))?;
            let capacity_check = Self::require_widget_capacity(&intl, &config, *preview, 1);
            let scene = config
                .edit_scene(&scene_id_key)
                .ok_or_else(|| scene_not_found(&intl, scene_id_key))?;

            if scene.get().kind == scene::SceneKind::Combined {
                reject_combined_when_no_slot_grid(&intl, &self.capabilities)?;
            }

            validate_widget_placement(&intl, scene.get(), &widget, None)?;

            if scene.get().enabled || *preview == Some(scene_id_key) {
                capacity_check?;
            }

            require_held_files(&intl, manifest, &widget.params, None, &self.upload_store)?;
            scene.into_mut().widgets.insert(widget.id, widget.clone());
            Self::save_config(&intl, &mut config).await?;

            self.coordinator.enqueue_configured_widget_registration(
                &config,
                accounts.accounts(),
                scene_id_key,
                widget.id,
            )
        };

        if let Some(registration) = registration {
            self.coordinator
                .finish_widget_registration(&self.config_handle, scene_id_key, registration)
                .await;
        }
        self.refresh_compositor_scenes().await;

        Response::ok(StringValue {
            value: widget_id,
            ..Default::default()
        })
    }

    async fn update_widget(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, web::UpdateWidgetRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let parsed = parse_update_widget_shape(&intl, request.to_owned_message())?;
        tokio::spawn(
            self.clone()
                .update_widget_transaction(Arc::clone(&intl), parsed),
        )
        .await
        .map_err(|error| internal_error(&intl, &format!("widget update task failed: {error}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::compositor::testing::{ASYNC_TEST_TIMEOUT, RecordingCompositor};
    use crate::web::grpc::tests::{
        assert_worded, no_session, reasons, status_text, the_reason, wire_request,
    };
    use bmc_field_schema::ViolationKind;
    use bmc_grpc::google::rpc::bad_request::FieldViolation;
    use connectrpc::ErrorCode;

    fn validate_widget_params(
        manifest: &bmc_widget_manifest::Manifest,
        params: &web::FieldValues,
        mode: ValidateMode,
    ) -> Result<
        BTreeMap<bmc_widget_manifest::ParamKey, bmc_widget_manifest::ParamValue>,
        FieldViolations,
    > {
        super::validate_widget_params(&english(), manifest, params, mode)
    }

    fn english() -> Arc<Intl> {
        bmc_intl::shared_formatter(bmc_intl::Language::EN)
    }

    fn param_value_from_wire(
        value: &web::FieldValue,
    ) -> Result<bmc_widget_manifest::ParamValue, String> {
        decode_wire_value(value).map_err(|unreadable| {
            violation_message(&english(), &ViolationKind::Unreadable(unreadable))
        })
    }

    fn parse_uuid_field(s: &str, path: &str, violations: &mut FieldViolations) -> Option<Uuid> {
        super::parse_uuid_field(&english(), s, path, violations)
    }

    fn parse_grid_axis(value: u32, path: &str, violations: &mut FieldViolations) -> Option<u8> {
        super::parse_grid_axis(&english(), value, path, violations)
    }

    fn parse_widget_size(
        size: EnumValue<web::WidgetSize>,
        path: &str,
        violations: &mut FieldViolations,
    ) -> Option<scene::WidgetPlacement> {
        super::parse_widget_size(&english(), size, path, violations)
    }

    fn parse_scene_cycling_transition(
        value: EnumValue<web::SceneCyclingTransition>,
    ) -> Result<SceneCyclingTransition, ConnectError> {
        super::parse_scene_cycling_transition(&english(), value)
    }

    fn reject_combined_when_no_slot_grid(caps: &HardwareCapabilities) -> Result<(), ConnectError> {
        super::reject_combined_when_no_slot_grid(&english(), caps)
    }

    fn reject_remove_widget_in_fullscreen(kind: &scene::SceneKind) -> Result<(), ConnectError> {
        super::reject_remove_widget_in_fullscreen(&english(), kind)
    }

    fn reject_update_widget_in_fullscreen(
        kind: &scene::SceneKind,
        new_position: &web::WidgetPosition,
        new_placement: &scene::WidgetPlacement,
    ) -> Result<(), ConnectError> {
        super::reject_update_widget_in_fullscreen(&english(), kind, new_position, new_placement)
    }

    fn validate_credential_bindings<S: std::hash::BuildHasher>(
        manifest: &bmc_widget_manifest::Manifest,
        bindings: &HashMap<String, String, S>,
        accounts: &IndexMap<AccountId, Account>,
    ) -> Result<BTreeMap<CredentialKey, AccountId>, FieldViolations> {
        super::validate_credential_bindings(&english(), manifest, bindings, accounts)
    }

    mod held_files;
    mod moved_params;
    mod params_version;
    mod placed_widget;
    mod refused_add;
    mod refused_update;
    mod reload_gate;
    mod remove_everywhere;

    fn wrapped_string(value: &str) -> StringValue {
        StringValue {
            value: value.to_owned(),
            ..Default::default()
        }
    }

    async fn preview_scene(
        service: &SceneManagementService,
        scene_id: &str,
    ) -> ServiceResult<ServiceStream<Empty>> {
        wire_request!(request, wrapped_string(scene_id));
        service.preview_scene(no_session(), request).await
    }

    async fn update_scene(
        service: &SceneManagementService,
        message: web::UpdateSceneRequest,
    ) -> ServiceResult<Empty> {
        wire_request!(request, message);
        service.update_scene(no_session(), request).await
    }

    async fn update_widget(
        service: &SceneManagementService,
        message: web::UpdateWidgetRequest,
    ) -> ServiceResult<Empty> {
        wire_request!(request, message);
        service.update_widget(no_session(), request).await
    }

    async fn add_widget(
        service: &SceneManagementService,
        message: web::AddWidgetRequest,
    ) -> ServiceResult<StringValue> {
        wire_request!(request, message);
        service.add_widget(no_session(), request).await
    }

    async fn add_fullscreen_scene(
        service: &SceneManagementService,
        message: web::AddFullscreenSceneRequest,
    ) -> ServiceResult<StringValue> {
        wire_request!(request, message);
        service.add_fullscreen_scene(no_session(), request).await
    }

    async fn clone_scene(
        service: &SceneManagementService,
        scene_id: &str,
    ) -> ServiceResult<StringValue> {
        wire_request!(request, wrapped_string(scene_id));
        service.clone_scene(no_session(), request).await
    }

    async fn remove_scene(
        service: &SceneManagementService,
        scene_id: &str,
    ) -> ServiceResult<Empty> {
        wire_request!(request, wrapped_string(scene_id));
        service.remove_scene(no_session(), request).await
    }

    async fn get_scenes(service: &SceneManagementService) -> ServiceResult<web::GetScenesResponse> {
        wire_request!(request, Empty::default());
        service.get_scenes(no_session(), request).await
    }

    async fn get_scene(
        service: &SceneManagementService,
        scene_id: &str,
    ) -> ServiceResult<web::SceneResponse> {
        wire_request!(request, wrapped_string(scene_id));
        service.get_scene(no_session(), request).await
    }

    async fn set_scene_cycling(
        service: &SceneManagementService,
        message: web::SetSceneCyclingRequest,
    ) -> ServiceResult<Empty> {
        wire_request!(request, message);
        service.set_scene_cycling(no_session(), request).await
    }

    #[test]
    fn reject_remove_widget_in_fullscreen_passes_for_combined() {
        assert!(reject_remove_widget_in_fullscreen(&scene::SceneKind::Combined).is_ok());
    }

    #[test]
    fn reject_remove_widget_in_fullscreen_rejects_with_failed_precondition() {
        let err = reject_remove_widget_in_fullscreen(&scene::SceneKind::Fullscreen)
            .expect_err("BUG: must reject fullscreen");
        assert_eq!(err.code, ErrorCode::FailedPrecondition);
    }

    #[test]
    fn reject_update_widget_in_fullscreen_passes_for_combined() {
        let pos = web::WidgetPosition { row: 1, col: 2 };
        let result = reject_update_widget_in_fullscreen(
            &scene::SceneKind::Combined,
            &pos,
            &scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 1,
                rows: 1,
            }),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn reject_update_widget_in_fullscreen_allows_full_size_at_origin() {
        let pos = web::WidgetPosition::default();
        let result = reject_update_widget_in_fullscreen(
            &scene::SceneKind::Fullscreen,
            &pos,
            &scene::WidgetPlacement::Fullscreen,
        );
        assert!(result.is_ok());
    }

    #[test]
    fn reject_update_widget_in_fullscreen_rejects_position_change() {
        let pos = web::WidgetPosition { row: 1, col: 0 };
        let err = reject_update_widget_in_fullscreen(
            &scene::SceneKind::Fullscreen,
            &pos,
            &scene::WidgetPlacement::Fullscreen,
        )
        .expect_err("BUG: must reject moved fullscreen widget");
        assert_eq!(err.code, ErrorCode::FailedPrecondition);
        assert!(err.message.as_deref().unwrap_or_default().contains("move"));
    }

    #[test]
    fn reject_update_widget_in_fullscreen_rejects_size_change() {
        let pos = web::WidgetPosition::default();
        let err = reject_update_widget_in_fullscreen(
            &scene::SceneKind::Fullscreen,
            &pos,
            &scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 1,
                rows: 1,
            }),
        )
        .expect_err("BUG: must reject resized fullscreen widget");
        assert_eq!(err.code, ErrorCode::FailedPrecondition);
        assert!(
            err.message
                .as_deref()
                .unwrap_or_default()
                .contains("resize")
        );
    }

    #[test]
    fn build_widget_params_seeds_required_with_default() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = single_param_manifest(
            "name",
            ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("hello".into()),
                placeholder: None,
            }),
            false,
        );
        let resolved =
            validate_widget_params(&manifest, &web::FieldValues::default(), ValidateMode::Add)
                .expect("BUG: defaults-only must validate");
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved.get("name"), Some(&PV::String("hello".into())));
    }

    #[test]
    fn build_widget_params_seeds_a_26_09_empty_required_default() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = single_param_manifest(
            "url",
            ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(String::new()),
                placeholder: None,
            }),
            false,
        );
        let resolved =
            validate_widget_params(&manifest, &web::FieldValues::default(), ValidateMode::Add)
                .expect(
                    "BUG: the UI adds the 26.09 image widget with no params, then opens its form",
                );
        assert_eq!(resolved.get("url"), Some(&PV::String(String::new())));
    }

    #[test]
    fn build_widget_params_seeds_optional_no_default_with_null() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = single_param_manifest(
            "name",
            ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: None,
                placeholder: None,
            }),
            true,
        );
        let resolved =
            validate_widget_params(&manifest, &web::FieldValues::default(), ValidateMode::Add)
                .expect("BUG: defaults-only must validate");
        assert_eq!(resolved.get("name"), Some(&PV::Null));
    }

    #[test]
    fn build_widget_params_override_wins() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = single_param_manifest(
            "name",
            ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("hello".into()),
                placeholder: None,
            }),
            false,
        );
        let mut overrides = web::FieldValues::default();
        overrides
            .fields
            .insert("name".to_owned(), string_value("world"));
        let resolved = validate_widget_params(&manifest, &overrides, ValidateMode::Add)
            .expect("BUG: override must validate");
        assert_eq!(resolved.get("name"), Some(&PV::String("world".into())));
    }

    #[test]
    fn build_widget_params_seeds_each_kind_with_default() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = manifest_with_params(&[
            (
                "s",
                ParamKind::String(StringParam {
                    format: None,
                    min_length: None,
                    max_length: None,
                    enum_values: vec![],
                    enum_control: EnumControl::Dropdown,
                    default_value: Some("x".into()),
                    placeholder: None,
                }),
                false,
            ),
            (
                "i",
                ParamKind::Integer(IntegerParam {
                    min: None,
                    max: None,
                    step: None,
                    unit: None,
                    enum_values: vec![],
                    enum_control: EnumControl::Dropdown,
                    default_value: Some(7),
                    placeholder: None,
                }),
                false,
            ),
            (
                "d",
                ParamKind::Double(DoubleParam {
                    min: None,
                    max: None,
                    step: None,
                    unit: None,
                    enum_values: vec![],
                    enum_control: EnumControl::Dropdown,
                    default_value: Some(2.5),
                    placeholder: None,
                }),
                false,
            ),
            (
                "b",
                ParamKind::Boolean(BooleanParam {
                    default_value: Some(true),
                }),
                false,
            ),
            (
                "t",
                ParamKind::Timezone(TimezoneParam {
                    default_value: Some("UTC".into()),
                    placeholder: None,
                }),
                false,
            ),
        ]);
        let resolved =
            validate_widget_params(&manifest, &web::FieldValues::default(), ValidateMode::Add)
                .expect("BUG: defaults-only must validate");
        assert_eq!(resolved.len(), 5);
        assert_eq!(resolved.get("s"), Some(&PV::String("x".into())));
        assert_eq!(resolved.get("i"), Some(&PV::Integer(7)));
        assert_eq!(resolved.get("d"), Some(&PV::Double(2.5)));
        assert_eq!(resolved.get("b"), Some(&PV::Boolean(true)));
        assert_eq!(resolved.get("t"), Some(&PV::String("UTC".into())));
    }

    #[test]
    fn params_to_field_values_round_trips_each_arm() {
        use bmc_widget_manifest::{ParamKey, ParamValue as PV};
        use web::field_value::Kind as VK;
        let key = |k: &str| ParamKey::try_new(k.to_owned()).expect("BUG: valid key");

        let map: BTreeMap<ParamKey, PV> = [
            (key("s"), PV::String("hello".into())),
            (key("i"), PV::Integer(42)),
            (key("d"), PV::Double(2.5)),
            (key("b"), PV::Boolean(false)),
            (key("n"), PV::Null),
            (
                key("l"),
                PV::List(vec![PV::String("NVDA".into()), PV::Integer(1)]),
            ),
            (
                key("o"),
                PV::Object(BTreeMap::from([(key("label"), PV::String("x".into()))])),
            ),
        ]
        .into_iter()
        .collect();

        let wire = params_to_field_values(&map);
        assert!(matches!(wire.fields["s"].kind, Some(VK::StringValue(_))));
        assert!(matches!(wire.fields["i"].kind, Some(VK::IntegerValue(42))));
        assert!(matches!(wire.fields["d"].kind, Some(VK::DoubleValue(_))));
        assert!(matches!(
            wire.fields["b"].kind,
            Some(VK::BooleanValue(false))
        ));
        assert!(matches!(wire.fields["n"].kind, Some(VK::NullValue(_))));
        assert!(matches!(wire.fields["l"].kind, Some(VK::ListValue(_))));
        assert!(matches!(wire.fields["o"].kind, Some(VK::ObjectValue(_))));

        let back: BTreeMap<ParamKey, PV> = wire
            .fields
            .iter()
            .map(|(k, v)| {
                let value = param_value_from_wire(v).expect("BUG: encoded values decode");
                (key(k), value)
            })
            .collect();
        assert_eq!(back, map);
    }

    #[test]
    fn validate_widget_params_list_for_a_scalar_param_is_a_type_mismatch() {
        let manifest = single_param_manifest(
            "color",
            ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("red".into()),
                placeholder: None,
            }),
            false,
        );
        let list = web::FieldValue {
            kind: Some(web::field_value::Kind::ListValue(web::FieldValueList {
                items: vec![string_value("red")],
            })),
        };
        let params = fields_one("color", list);
        assert_eq!(first_violation_desc(&manifest, &params), "Must be text");
    }

    #[test]
    fn validate_widget_params_reports_an_invalid_nested_key_at_its_param() {
        let manifest = single_param_manifest(
            "color",
            ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("red".into()),
                placeholder: None,
            }),
            false,
        );
        let object = web::FieldValue {
            kind: Some(web::field_value::Kind::ObjectValue(fields_one(
                "not a key",
                string_value("x"),
            ))),
        };
        let params = fields_one("color", object);
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Invalid field name: not a key!"
        );
    }

    fn counts_manifest(
        min_items: usize,
        max_items: usize,
        default_value: Vec<bmc_widget_manifest::ParamValue>,
    ) -> bmc_widget_manifest::Manifest {
        single_param_manifest(
            "counts",
            ParamKind::Array(ArrayParam {
                items: ListItems::Scalar {
                    kind: ScalarKind::Integer(IntegerParam {
                        min: None,
                        max: Some(5),
                        step: None,
                        unit: None,
                        enum_values: vec![],
                        enum_control: EnumControl::Dropdown,
                        default_value: None,
                        placeholder: None,
                    }),
                    unique: false,
                },
                min_items,
                max_items,
                default_value,
            }),
            false,
        )
    }

    fn list_value(items: Vec<web::FieldValue>) -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::ListValue(web::FieldValueList {
                items,
            })),
        }
    }

    fn violations_of(
        manifest: &bmc_widget_manifest::Manifest,
        params: &web::FieldValues,
    ) -> Vec<(String, String)> {
        let violations = validate_widget_params(manifest, params, ValidateMode::Add)
            .expect_err("BUG: expected at least one violation");
        let v: Vec<bmc_grpc::google::rpc::bad_request::FieldViolation> = violations.into();
        v.into_iter().map(|v| (v.field, v.description)).collect()
    }

    #[test]
    fn validate_widget_params_array_seeds_its_default_list() {
        use bmc_widget_manifest::ParamValue as PV;
        let default_list = vec![PV::Integer(1), PV::Integer(2)];
        let manifest = counts_manifest(0, 3, default_list.clone());
        let params =
            validate_widget_params(&manifest, &web::FieldValues::default(), ValidateMode::Add)
                .expect("BUG: an omitted array takes its default");
        assert_eq!(params.values().next(), Some(&PV::List(default_list)));
    }

    #[test]
    fn validate_widget_params_array_accepts_a_list_within_its_bounds() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = counts_manifest(1, 3, vec![PV::Integer(1)]);
        let params = fields_one(
            "counts",
            list_value(vec![integer_value(5), integer_value(0)]),
        );
        let params = validate_widget_params(&manifest, &params, ValidateMode::Update)
            .expect("BUG: the list fits its bounds");
        assert_eq!(
            params.values().next(),
            Some(&PV::List(vec![PV::Integer(5), PV::Integer(0)]))
        );
    }

    #[test]
    fn validate_widget_params_array_reports_its_count_at_the_param() {
        use bmc_widget_manifest::ParamValue as PV;
        let manifest = counts_manifest(1, 2, vec![PV::Integer(1)]);
        let too_few = fields_one("counts", list_value(vec![]));
        assert_eq!(
            violations_of(&manifest, &too_few),
            [(
                r#"params["counts"]"#.to_owned(),
                "Must have at least 1 item".to_owned()
            )]
        );
        let too_many = fields_one("counts", list_value(vec![integer_value(1); 3]));
        assert_eq!(
            violations_of(&manifest, &too_many),
            [(
                r#"params["counts"]"#.to_owned(),
                "Must have at most 2 items".to_owned()
            )]
        );
    }

    #[test]
    fn validate_widget_params_array_reports_each_bad_item_at_its_index() {
        let manifest = counts_manifest(0, 4, vec![]);
        let params = fields_one(
            "counts",
            list_value(vec![
                integer_value(1),
                integer_value(9),
                string_value("x"),
                null_value(),
            ]),
        );
        assert_eq!(
            violations_of(&manifest, &params),
            [
                (
                    r#"params["counts"][1]"#.to_owned(),
                    "Must be at most 5".to_owned()
                ),
                (
                    r#"params["counts"][2]"#.to_owned(),
                    "Must be a whole number".to_owned()
                ),
                (
                    r#"params["counts"][3]"#.to_owned(),
                    "Missing value!".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn validate_widget_params_array_rejects_a_scalar() {
        let manifest = counts_manifest(0, 4, vec![]);
        let params = fields_one("counts", integer_value(1));
        assert_eq!(first_violation_desc(&manifest, &params), "Must be a list");
    }

    fn over_cap_string() -> web::FieldValue {
        string_value(&"x".repeat(bmc_widget_manifest::MAX_PARAM_STRING_LENGTH + 1))
    }

    fn string_kind() -> StringParam {
        StringParam {
            format: None,
            min_length: None,
            max_length: None,
            enum_values: vec![],
            enum_control: EnumControl::Dropdown,
            default_value: Some("x".into()),
            placeholder: None,
        }
    }

    #[test]
    fn validate_widget_params_string_over_the_length_cap_rejects() {
        let manifest = single_param_manifest("label", ParamKind::String(string_kind()), false);
        let params = fields_one("label", over_cap_string());
        assert_eq!(
            first_violation_desc(&manifest, &params),
            format!(
                "Must be at most {} bytes",
                bmc_widget_manifest::MAX_PARAM_STRING_LENGTH
            )
        );
    }

    fn links_manifest() -> bmc_widget_manifest::Manifest {
        let def: ParamDefinition = serde_json::from_value(serde_json::json!({
            "name": "Links",
            "type": "array",
            "items": {
                "type": "object",
                "fields": {
                    "label": { "name": "Label", "type": "string" },
                    "url": { "name": "URL", "type": "string", "optional": true },
                },
            },
            "max_items": 3,
        }))
        .expect("BUG: the links definition parses");
        single_param_manifest("links", def.kind, false)
    }

    fn object_value(fields: &[(&str, web::FieldValue)]) -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::ObjectValue(web::FieldValues {
                fields: fields
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), value.clone()))
                    .collect(),
            })),
        }
    }

    #[test]
    fn an_unreadable_top_level_value_keeps_the_bare_message() {
        assert_eq!(
            param_value_from_wire(&unset_value()),
            Err("This value has no type!".to_owned())
        );
    }

    #[test]
    fn an_unreadable_nested_value_names_where_it_sits() {
        let links = list_value(vec![
            object_value(&[("label", string_value("Home"))]),
            object_value(&[("label", unset_value())]),
        ]);
        assert_eq!(
            param_value_from_wire(&links),
            Err(r#"The value at [1]["label"] has no type!"#.to_owned())
        );
    }

    #[test]
    fn a_row_with_an_invalid_field_key_names_its_row() {
        let links = list_value(vec![object_value(&[("1bad", string_value("x"))])]);
        assert_eq!(
            param_value_from_wire(&links),
            Err("Invalid field name at [0]: 1bad!".to_owned())
        );
    }

    #[test]
    fn validate_widget_params_object_row_fills_an_omitted_optional_field_with_null() {
        use bmc_widget_manifest::ParamValue as PV;
        let params = fields_one(
            "links",
            list_value(vec![object_value(&[("label", string_value("Home"))])]),
        );
        let params = validate_widget_params(&links_manifest(), &params, ValidateMode::Update)
            .expect("BUG: a row with its required field set validates");
        let key =
            |k: &str| bmc_widget_manifest::ParamKey::try_new(k.to_owned()).expect("BUG: valid key");
        let row = PV::Object(
            [
                (key("label"), PV::String("Home".into())),
                (key("url"), PV::Null),
            ]
            .into(),
        );
        assert_eq!(params.values().next(), Some(&PV::List(vec![row])));
    }

    #[test]
    fn validate_widget_params_object_row_reports_each_field_at_its_path() {
        let params = fields_one(
            "links",
            list_value(vec![
                object_value(&[("url", string_value("https://braiins.com"))]),
                object_value(&[("label", string_value("Pool")), ("icon", string_value("x"))]),
                string_value("not a row"),
            ]),
        );
        assert_eq!(
            violations_of(&links_manifest(), &params),
            [
                (
                    r#"params["links"][0]["label"]"#.to_owned(),
                    "Missing value!".to_owned()
                ),
                (
                    r#"params["links"][1]["icon"]"#.to_owned(),
                    "Unknown field!".to_owned()
                ),
                (
                    r#"params["links"][2]"#.to_owned(),
                    "Must be an object".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn validate_widget_params_object_row_checks_each_field_against_its_kind() {
        let params = fields_one(
            "links",
            list_value(vec![object_value(&[("label", integer_value(7))])]),
        );
        assert_eq!(
            violations_of(&links_manifest(), &params),
            [(
                r#"params["links"][0]["label"]"#.to_owned(),
                "Must be text".to_owned()
            )]
        );
    }

    #[test]
    fn param_definition_to_proto_object_items() {
        use web::array_item_kind::Kind as ItemKindProto;
        use web::manifest_param_definition::Kind;
        use web::object_field_definition::Kind as FieldKind;
        let manifest = links_manifest();
        let (key, def) = manifest
            .params
            .first()
            .expect("BUG: the manifest has one param");
        let Some(Kind::ParamArray(pa)) = param_definition_to_proto(key.as_str(), def).kind else {
            panic!("BUG: expected param_array arm");
        };
        let Some(ItemKindProto::ParamObject(object)) = pa.items.into_option().and_then(|i| i.kind)
        else {
            panic!("BUG: expected a param_object item kind");
        };
        let fields: Vec<_> = object
            .fields
            .iter()
            .map(|f| {
                (
                    f.key.as_str(),
                    f.is_optional,
                    matches!(f.kind, Some(FieldKind::ParamString(_))),
                )
            })
            .collect();
        assert_eq!(fields, [("label", false, true), ("url", true, true)]);
    }

    #[test]
    fn validate_widget_params_list_item_over_the_length_cap_rejects_at_its_index() {
        let manifest = single_param_manifest(
            "symbols",
            ParamKind::Array(ArrayParam {
                items: ListItems::Scalar {
                    kind: ScalarKind::String(string_kind()),
                    unique: false,
                },
                min_items: 0,
                max_items: 2,
                default_value: vec![],
            }),
            false,
        );
        let params = fields_one(
            "symbols",
            list_value(vec![string_value("NVDA"), over_cap_string()]),
        );
        let [(field, _)] = violations_of(&manifest, &params)
            .try_into()
            .expect("BUG: only the over-cap item fails");
        assert_eq!(field, r#"params["symbols"][1]"#);
    }

    fn string_value(s: &str) -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::StringValue(s.to_owned())),
        }
    }
    fn integer_value(i: i32) -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::IntegerValue(i)),
        }
    }
    fn double_value(d: f64) -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::DoubleValue(d)),
        }
    }
    fn boolean_value(b: bool) -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::BooleanValue(b)),
        }
    }
    fn null_value() -> web::FieldValue {
        web::FieldValue {
            kind: Some(web::field_value::Kind::NullValue(Empty::default())),
        }
    }
    fn unset_value() -> web::FieldValue {
        web::FieldValue { kind: None }
    }

    fn single_param_manifest(
        key: &str,
        kind: bmc_widget_manifest::ParamKind,
        is_optional: bool,
    ) -> bmc_widget_manifest::Manifest {
        let param = bmc_widget_manifest::ParamDefinition {
            name: "Test".into(),
            description: None,
            is_optional,
            kind,
        };
        let pk: bmc_widget_manifest::ParamKey =
            serde_json::from_str(&format!("\"{key}\"")).expect("BUG: valid key");
        let mut params = indexmap::IndexMap::new();
        params.insert(pk, param);
        bmc_widget_manifest::Manifest {
            uid: uuid::Uuid::new_v4(),
            version: semver::Version::new(1, 0, 0),
            name: "T".into(),
            subname: None,
            description: "T".into(),
            config_help: None,
            author: None,
            binary: std::path::PathBuf::from("bin/test"),
            icon: None,
            category: bmc_widget_manifest::WidgetCategory::Misc,
            settings: vec![],
            supported_viewports: vec![bmc_widget_manifest::WidgetViewportConstraint {
                viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
                min_width: Some(317),
                max_width: Some(317),
                min_height: Some(238),
                max_height: Some(238),
                min_dpi: Some(1),
                max_dpi: Some(1),
            }],
            params,
            credentials: indexmap::IndexMap::new(),
            programs: bmc_widget_manifest::Programs::default(),
        }
    }

    fn manifest_with_params(
        entries: &[(&str, bmc_widget_manifest::ParamKind, bool)],
    ) -> bmc_widget_manifest::Manifest {
        let mut params = indexmap::IndexMap::new();
        for (key, kind, is_optional) in entries {
            let pk: bmc_widget_manifest::ParamKey =
                serde_json::from_str(&format!("\"{key}\"")).expect("BUG: valid key");
            let param = bmc_widget_manifest::ParamDefinition {
                name: "Test".into(),
                description: None,
                is_optional: *is_optional,
                kind: kind.clone(),
            };
            params.insert(pk, param);
        }
        bmc_widget_manifest::Manifest {
            uid: uuid::Uuid::new_v4(),
            version: semver::Version::new(1, 0, 0),
            name: "T".into(),
            subname: None,
            description: "T".into(),
            config_help: None,
            author: None,
            binary: std::path::PathBuf::from("bin/test"),
            icon: None,
            category: bmc_widget_manifest::WidgetCategory::Misc,
            settings: vec![],
            supported_viewports: vec![bmc_widget_manifest::WidgetViewportConstraint {
                viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
                min_width: Some(317),
                max_width: Some(317),
                min_height: Some(238),
                max_height: Some(238),
                min_dpi: Some(1),
                max_dpi: Some(1),
            }],
            params,
            credentials: indexmap::IndexMap::new(),
            programs: bmc_widget_manifest::Programs::default(),
        }
    }

    fn fields_one(key: &str, value: web::FieldValue) -> web::FieldValues {
        web::FieldValues {
            fields: [(key.to_owned(), value)].into_iter().collect(),
        }
    }

    /// `keep()` because the handle outlives this call: a `TempDir` dropped here
    /// would leave it pointing into a deleted directory.
    async fn empty_secret_store() -> Arc<RwLock<SecretStoreHandle>> {
        let dir = tempfile::tempdir().expect("BUG: tempdir").keep();
        let store = SecretStoreHandle::init(&dir.join("config.json")).await;
        Arc::new(RwLock::new(store))
    }

    /// `keep()` for the same reason as `empty_secret_store`.
    fn empty_upload_store() -> Arc<crate::uploads::UploadStore> {
        let dir = tempfile::tempdir().expect("BUG: tempdir").keep();
        Arc::new(crate::uploads::UploadStore::new(
            dir,
            crate::uploads::UPLOADS_BUDGET_BYTES,
        ))
    }

    fn manifest_with_credentials(entries: &[(&str, &str, bool)]) -> bmc_widget_manifest::Manifest {
        let mut manifest = manifest_with_params(&[]);
        for (key, type_id, required) in entries {
            let key: CredentialKey =
                serde_json::from_str(&format!("\"{key}\"")).expect("BUG: valid key");
            let slot = bmc_widget_manifest::CredentialSlot {
                type_id: (*type_id).to_owned(),
                label: "Test".into(),
                description: None,
                required: *required,
            };
            manifest.credentials.insert(key, slot);
        }
        manifest
    }

    fn account_of_type(id: &str, type_id: &str) -> (AccountId, Account) {
        let id = AccountId::from_str(id).expect("BUG: non-empty id");
        let account = Account {
            id: id.clone(),
            type_id: type_id.to_owned(),
            name: "Test".into(),
            field_values: indexmap::IndexMap::new(),
            allow_hosts: Vec::new(),
            created_at: chrono::Utc::now(),
        };
        (id, account)
    }

    /// Build a coordinator whose registry holds exactly one widget, declaring `slots`.
    async fn coordinator_declaring(
        widget_type_id: Uuid,
        slots: &[(&str, &str, bool)],
        secret_store: Arc<RwLock<SecretStoreHandle>>,
    ) -> (Coordinator, Arc<RecordingCompositor>) {
        let mut manifest = manifest_with_credentials(slots);
        manifest.uid = widget_type_id;
        let registry = Arc::new(WidgetRegistry::new(vec![
            crate::widget::WidgetInfo::for_test(
                manifest,
                std::path::PathBuf::from("/test/widgets/test-widget"),
                std::path::PathBuf::from("/test/widgets/test-widget/bin/widget"),
                None,
            ),
        ]));
        let compositor = Arc::new(RecordingCompositor::default());
        let compositor_trait: Arc<dyn crate::compositor::Compositor> = compositor.clone();
        let widget_manager = crate::widget::WidgetManager::init(Vec::new(), false).await;
        (
            Coordinator::new(
                widget_manager,
                compositor_trait,
                Some("test-display".to_owned()),
                registry,
                bmc100_caps(None),
                secret_store,
                empty_upload_store(),
            ),
            compositor,
        )
    }

    async fn store_holding(id: &str, type_id: &str) -> (Arc<RwLock<SecretStoreHandle>>, AccountId) {
        let store = empty_secret_store().await;
        let (account_id, account) = account_of_type(id, type_id);
        store
            .write()
            .await
            .accounts_mut()
            .insert(account_id.clone(), account);
        (store, account_id)
    }

    fn widget_bound_to(widget_type_id: Uuid, slot: &str, account_id: &AccountId) -> scene::Widget {
        let mut widget = scene::Scene::fullscreen(widget_type_id, BTreeMap::new())
            .widgets
            .into_values()
            .next()
            .expect("BUG: a fullscreen scene holds one widget");
        let key: CredentialKey =
            serde_json::from_str(&format!("\"{slot}\"")).expect("BUG: valid key");
        widget.credential_bindings.insert(key, account_id.clone());
        widget
    }

    /// The pair matters: without the positive case, a resolver that always yielded
    /// nothing would satisfy the negative one.
    #[tokio::test]
    async fn resolution_honours_a_slot_the_installed_manifest_declares() {
        let widget_type_id = Uuid::new_v4();
        let (store, account_id) =
            store_holding("a-1", credential::BuiltinType::BraiinsPool.id()).await;
        let (coordinator, _) = coordinator_declaring(
            widget_type_id,
            &[("pool", credential::BuiltinType::BraiinsPool.id(), true)],
            store,
        )
        .await;

        let resolved = coordinator
            .resolve_credentials(&widget_bound_to(widget_type_id, "pool", &account_id))
            .await
            .expect("installed manifest must resolve credentials");

        assert_eq!(resolved.secrets.slot_count(), 1);
    }

    /// Stored config outlives the manifest that authorised it, so the check has to
    /// run where resolution does and not only at the write path.
    #[tokio::test]
    async fn resolution_withholds_a_slot_the_installed_manifest_dropped() {
        let widget_type_id = Uuid::new_v4();
        let (store, account_id) =
            store_holding("a-1", credential::BuiltinType::BraiinsPool.id()).await;
        let (coordinator, _) = coordinator_declaring(widget_type_id, &[], store).await;

        let resolved = coordinator
            .resolve_credentials(&widget_bound_to(widget_type_id, "pool", &account_id))
            .await
            .expect("installed manifest must resolve credentials");

        assert_eq!(
            resolved.secrets.slot_count(),
            0,
            "a widget must not be handed a secret for a slot its manifest no longer declares"
        );
        assert!(resolved.view.is_empty());
    }

    /// An account whose type no longer matches the redeclared slot is the other half:
    /// the slot still exists, so only the type comparison can reject it.
    #[tokio::test]
    async fn resolution_withholds_a_slot_redeclared_with_another_type() {
        let widget_type_id = Uuid::new_v4();
        let (store, account_id) =
            store_holding("a-1", credential::BuiltinType::BraiinsPool.id()).await;
        let (coordinator, _) = coordinator_declaring(
            widget_type_id,
            &[("pool", credential::BuiltinType::GenericToken.id(), true)],
            store,
        )
        .await;

        let resolved = coordinator
            .resolve_credentials(&widget_bound_to(widget_type_id, "pool", &account_id))
            .await
            .expect("installed manifest must resolve credentials");

        assert_eq!(resolved.secrets.slot_count(), 0);
    }

    fn binding_violations(
        manifest: &bmc_widget_manifest::Manifest,
        bindings: &[(&str, &str)],
        accounts: &IndexMap<AccountId, Account>,
    ) -> Vec<FieldViolation> {
        let bindings: HashMap<String, String> = bindings
            .iter()
            .map(|(key, id)| ((*key).to_owned(), (*id).to_owned()))
            .collect();
        match validate_credential_bindings(manifest, &bindings, accounts) {
            Ok(_) => vec![],
            Err(violations) => violations.into(),
        }
    }

    #[test]
    fn credential_binding_of_a_matching_account_is_stored_typed() {
        let manifest =
            manifest_with_credentials(&[("pool", credential::BuiltinType::BraiinsPool.id(), true)]);
        let (id, account) = account_of_type("acct-1", credential::BuiltinType::BraiinsPool.id());
        let accounts = indexmap::indexmap! { id.clone() => account };

        let typed = validate_credential_bindings(
            &manifest,
            &[("pool".to_owned(), "acct-1".to_owned())]
                .into_iter()
                .collect::<HashMap<_, _>>(),
            &accounts,
        )
        .expect("BUG: a matching account must validate");

        assert_eq!(typed.len(), 1);
        assert_eq!(typed.values().next(), Some(&id));
    }

    #[test]
    fn credential_binding_of_an_unknown_account_is_rejected() {
        let manifest =
            manifest_with_credentials(&[("pool", credential::BuiltinType::BraiinsPool.id(), true)]);
        let violations = binding_violations(&manifest, &[("pool", "acct-gone")], &IndexMap::new());

        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, r#"credential_bindings["pool"]"#);
        assert_eq!(violations[0].description, "Account not found!");
    }

    #[test]
    fn credential_binding_of_a_wrong_type_account_is_rejected() {
        let manifest =
            manifest_with_credentials(&[("pool", credential::BuiltinType::BraiinsPool.id(), true)]);
        let (id, account) = account_of_type("acct-1", credential::BuiltinType::GenericToken.id());
        let accounts = indexmap::indexmap! { id => account };
        let violations = binding_violations(&manifest, &[("pool", "acct-1")], &accounts);

        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].description,
            "This account is of a different type!"
        );
    }

    #[test]
    fn credential_binding_of_a_slot_the_manifest_does_not_declare_is_rejected() {
        let manifest = manifest_with_credentials(&[(
            "pool",
            credential::BuiltinType::BraiinsPool.id(),
            false,
        )]);
        let violations = binding_violations(&manifest, &[("mystery", "acct-1")], &IndexMap::new());

        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, r#"credential_bindings["mystery"]"#);
        assert_eq!(
            violations[0].description,
            "This widget does not use this account!"
        );
    }

    #[test]
    fn an_empty_credential_binding_unbinds_the_slot() {
        let manifest =
            manifest_with_credentials(&[("pool", credential::BuiltinType::BraiinsPool.id(), true)]);
        let (id, account) = account_of_type("acct-1", credential::BuiltinType::BraiinsPool.id());
        let accounts = indexmap::indexmap! { id => account };

        let typed = validate_credential_bindings(
            &manifest,
            &[("pool".to_owned(), String::new())]
                .into_iter()
                .collect::<HashMap<_, _>>(),
            &accounts,
        )
        .expect("BUG: unbinding must validate");

        assert!(typed.is_empty(), "an empty id must not bind anything");
    }

    #[test]
    fn a_required_credential_slot_may_stay_unbound() {
        let manifest =
            manifest_with_credentials(&[("pool", credential::BuiltinType::BraiinsPool.id(), true)]);
        let typed = validate_credential_bindings(&manifest, &HashMap::new(), &IndexMap::new())
            .expect("BUG: a required slot must never block saving");

        assert!(typed.is_empty());
    }

    fn violation_count(
        manifest: &bmc_widget_manifest::Manifest,
        params: &web::FieldValues,
        mode: ValidateMode,
    ) -> usize {
        match validate_widget_params(manifest, params, mode) {
            Ok(_) => 0,
            Err(violations) => {
                let v: Vec<FieldViolation> = violations.into();
                v.len()
            }
        }
    }

    #[test]
    fn validate_widget_params_string_string_value_accepts() {
        let manifest = single_param_manifest(
            "color",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("red".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("color", string_value("blue"));
        assert!(validate_widget_params(&manifest, &params, ValidateMode::Add).is_ok());
    }

    #[test]
    fn validate_widget_params_string_double_value_rejects() {
        let manifest = single_param_manifest(
            "color",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("red".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("color", double_value(1.0));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_double_for_integer_rejects() {
        let manifest = single_param_manifest(
            "count",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("count", double_value(5.0));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_integer_for_double_reads_as_a_double() {
        let manifest = single_param_manifest(
            "ratio",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0.5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("ratio", integer_value(1));
        let typed = validate_widget_params(&manifest, &params, ValidateMode::Add)
            .expect("BUG: a whole number is a valid double");
        assert_eq!(typed["ratio"], bmc_widget_manifest::ParamValue::Double(1.0));
    }

    #[test]
    fn validate_widget_params_unset_kind_rejects() {
        let manifest = single_param_manifest(
            "flag",
            bmc_widget_manifest::ParamKind::Boolean(BooleanParam {
                default_value: Some(false),
            }),
            false,
        );
        let params = fields_one("flag", unset_value());
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_null_value_on_required_rejects() {
        let manifest = single_param_manifest(
            "name",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("x".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("name", null_value());
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_null_value_on_optional_accepts() {
        let manifest = single_param_manifest(
            "label",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: None,
                placeholder: None,
            }),
            true,
        );
        let params = fields_one("label", null_value());
        assert!(validate_widget_params(&manifest, &params, ValidateMode::Add).is_ok());
    }

    #[test]
    fn validate_widget_params_double_nan_rejects() {
        let manifest = single_param_manifest(
            "val",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(1.0),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("val", double_value(f64::NAN));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_double_inf_rejects() {
        let manifest = single_param_manifest(
            "val",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(1.0),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("val", double_value(f64::INFINITY));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_integer_below_min_rejects() {
        let manifest = single_param_manifest(
            "n",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: Some(5),
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("n", integer_value(4));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_integer_above_max_rejects() {
        let manifest = single_param_manifest(
            "n",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: None,
                max: Some(10),
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("n", integer_value(11));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_double_below_min_rejects() {
        let manifest = single_param_manifest(
            "ratio",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: Some(0.0),
                max: Some(1.0),
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0.5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("ratio", double_value(-0.1));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_enum_value_not_in_options_rejects() {
        let manifest = single_param_manifest(
            "style",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![
                    bmc_widget_manifest::StringOption {
                        value: "dark".into(),
                        label: "Dark".into(),
                    },
                    bmc_widget_manifest::StringOption {
                        value: "light".into(),
                        label: "Light".into(),
                    },
                ],
                enum_control: EnumControl::Dropdown,
                default_value: Some("dark".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("style", string_value("solarized"));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn validate_widget_params_enum_value_in_options_accepts() {
        let manifest = single_param_manifest(
            "style",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![
                    bmc_widget_manifest::StringOption {
                        value: "dark".into(),
                        label: "Dark".into(),
                    },
                    bmc_widget_manifest::StringOption {
                        value: "light".into(),
                        label: "Light".into(),
                    },
                ],
                enum_control: EnumControl::Dropdown,
                default_value: Some("dark".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("style", string_value("light"));
        assert!(validate_widget_params(&manifest, &params, ValidateMode::Add).is_ok());
    }

    #[test]
    fn validate_widget_params_unknown_key_rejects() {
        let manifest = single_param_manifest(
            "known",
            bmc_widget_manifest::ParamKind::Boolean(BooleanParam {
                default_value: Some(true),
            }),
            false,
        );
        let params = fields_one("unknown", boolean_value(true));
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Add), 1);
    }

    #[test]
    fn every_refused_scene_field_is_worded() {
        let manifest =
            manifest_with_credentials(&[("pool", credential::BuiltinType::BraiinsPool.id(), true)]);
        let (id, account) = account_of_type("1", credential::BuiltinType::GenericToken.id());
        let accounts = IndexMap::from([(id, account)]);
        let unreadable = [
            web::FieldValue::default(),
            list_value(vec![web::FieldValue::default()]),
            object_value(&[("1", boolean_value(true))]),
            list_value(vec![object_value(&[("1", boolean_value(true))])]),
        ];
        assert_worded(|intl| {
            let binding = |key: &str, id: &str| {
                let bindings = HashMap::from([(key.to_owned(), id.to_owned())]);
                super::validate_credential_bindings(intl, &manifest, &bindings, &accounts)
                    .expect_err("BUG: the binding is refused")
            };
            let mut fields = FieldViolations::new();
            let _ = super::parse_uuid_field(intl, "1", "id", &mut fields);
            let _ = super::parse_grid_axis(intl, u32::MAX, "row", &mut fields);
            let _ = super::parse_widget_size(
                intl,
                web::WidgetSize::Unspecified.into(),
                "size",
                &mut fields,
            );
            let _ = super::parse_widget_size(intl, EnumValue::Unknown(9999), "size", &mut fields);
            let params = fields_one("1", boolean_value(true));
            let unknown_param =
                super::validate_widget_params(intl, &manifest, &params, ValidateMode::Add)
                    .expect_err("BUG: the manifest declares no such param");

            let mut refusals = vec![
                the_reason(binding("pool", "2")),
                the_reason(binding("pool", "1")),
                the_reason(binding("1", "1")),
                the_reason(unknown_param),
            ];
            refusals.extend(reasons::<4>(fields));
            for transition in [
                web::SceneCyclingTransition::Unspecified.into(),
                EnumValue::Unknown(9999),
            ] {
                let refused = super::parse_scene_cycling_transition(intl, transition)
                    .expect_err("BUG: the transition is refused");
                refusals.push(status_text(&refused));
            }
            for value in &unreadable {
                let unreadable =
                    decode_wire_value(value).expect_err("BUG: the value cannot be read");
                refusals.push(violation_message(
                    intl,
                    &ViolationKind::Unreadable(unreadable),
                ));
            }
            refusals
        });
    }

    #[test]
    fn every_scene_refusal_status_is_worded() {
        assert_worded(|intl| {
            let refused =
                |result: Result<(), ConnectError>| status_text(&result.expect_err("BUG: refused"));
            let fullscreen = scene::SceneKind::Fullscreen;
            let placed = scene_with_widget(Uuid::new_v4(), BTreeMap::new());
            let widget = placed
                .widgets
                .values()
                .next()
                .expect("BUG: the scene holds a widget")
                .clone();
            let mut past_the_edge = widget.clone();
            past_the_edge.position.row = 1;
            vec![
                refused(super::validate_widget_placement(
                    intl,
                    &placed,
                    &past_the_edge,
                    None,
                )),
                refused(super::validate_widget_placement(
                    intl, &placed, &widget, None,
                )),
                status_text(&super::invalid_scene_id(intl, "1")),
                status_text(&super::invalid_widget_id(intl, "1")),
                status_text(&super::scene_not_found(intl, 1)),
                status_text(&super::widget_not_found(intl, 1)),
                status_text(&super::widget_not_installed(intl)),
                status_text(&super::size_not_supported(intl)),
                status_text(&super::widget_lacks_size(intl, 1)),
                status_text(&super::cycle_duration_too_short(intl)),
                status_text(&super::bad_request_status(intl, FieldViolations::new())),
                status_text(&super::live_params_status(
                    intl,
                    &crate::compositor::CompositorError::NotStarted,
                )),
                refused(super::reject_combined_when_no_slot_grid(
                    intl,
                    &bmc100_caps(None),
                )),
                refused(super::reject_remove_widget_in_fullscreen(intl, &fullscreen)),
                refused(super::reject_update_widget_in_fullscreen(
                    intl,
                    &fullscreen,
                    &web::WidgetPosition { row: 1, col: 0 },
                    &scene::WidgetPlacement::Fullscreen,
                )),
                refused(super::reject_update_widget_in_fullscreen(
                    intl,
                    &fullscreen,
                    &web::WidgetPosition::default(),
                    &scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                        columns: 1,
                        rows: 1,
                    }),
                )),
            ]
        });
    }

    #[test]
    fn validate_widget_params_update_missing_key_rejects() {
        let manifest = single_param_manifest(
            "flag",
            bmc_widget_manifest::ParamKind::Boolean(BooleanParam {
                default_value: Some(false),
            }),
            false,
        );
        let params = web::FieldValues::default();
        assert_eq!(violation_count(&manifest, &params, ValidateMode::Update), 1);
    }

    #[test]
    fn validate_widget_params_add_missing_key_accepts() {
        let manifest = single_param_manifest(
            "flag",
            bmc_widget_manifest::ParamKind::Boolean(BooleanParam {
                default_value: Some(false),
            }),
            false,
        );
        let params = web::FieldValues::default();
        assert!(validate_widget_params(&manifest, &params, ValidateMode::Add).is_ok());
    }

    #[test]
    fn validate_widget_params_accumulates_per_field_violations() {
        let manifest = manifest_with_params(&[
            (
                "n",
                bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                    min: Some(0),
                    max: Some(10),
                    step: None,
                    unit: None,
                    enum_values: vec![],
                    enum_control: EnumControl::Dropdown,
                    default_value: Some(5),
                    placeholder: None,
                }),
                false,
            ),
            (
                "color",
                bmc_widget_manifest::ParamKind::String(StringParam {
                    format: None,
                    min_length: None,
                    max_length: None,
                    enum_values: vec![bmc_widget_manifest::StringOption {
                        value: "red".into(),
                        label: "Red".into(),
                    }],
                    enum_control: EnumControl::Dropdown,
                    default_value: Some("red".into()),
                    placeholder: None,
                }),
                false,
            ),
        ]);
        let params = web::FieldValues {
            fields: [
                ("n".to_owned(), integer_value(99)),
                ("color".to_owned(), string_value("blue")),
            ]
            .into_iter()
            .collect(),
        };

        let violations = validate_widget_params(&manifest, &params, ValidateMode::Add)
            .expect_err("BUG: must reject both fields");
        let v: Vec<FieldViolation> = violations.into();
        assert_eq!(v.len(), 2, "both broken fields must be reported");

        let fields: std::collections::HashSet<&str> = v.iter().map(|x| x.field.as_str()).collect();
        assert!(fields.contains(r#"params["n"]"#));
        assert!(fields.contains(r#"params["color"]"#));
    }

    #[test]
    fn add_widget_request_shape_errors_accumulate_in_one_response() {
        let mut v = FieldViolations::new();
        assert!(parse_uuid_field("not-a-uuid", "scene_id", &mut v).is_none());
        assert!(parse_grid_axis(999, "position.row", &mut v).is_none());
        assert!(parse_widget_size(web::WidgetSize::Unspecified.into(), "size", &mut v).is_none());

        let violations: Vec<FieldViolation> = v.into();
        assert_eq!(violations.len(), 3);
        let fields: std::collections::HashSet<&str> =
            violations.iter().map(|x| x.field.as_str()).collect();
        assert!(fields.contains("scene_id"));
        assert!(fields.contains("position.row"));
        assert!(fields.contains("size"));
    }

    #[test]
    fn param_definition_to_proto_string_with_enum() {
        use bmc_widget_manifest::{ParamDefinition, ParamKind, StringOption};
        use web::manifest_param_definition::Kind;
        let p = ParamDefinition {
            name: "Style".into(),
            description: None,
            is_optional: false,
            kind: ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![
                    StringOption {
                        value: "a".into(),
                        label: "A".into(),
                    },
                    StringOption {
                        value: "b".into(),
                        label: "B".into(),
                    },
                ],
                enum_control: EnumControl::Dropdown,
                default_value: Some("a".into()),
                placeholder: None,
            }),
        };
        let proto = param_definition_to_proto("style", &p);
        assert_eq!(proto.key, "style");
        assert!(!proto.is_optional);
        let Some(Kind::ParamString(ps)) = proto.kind else {
            panic!("BUG: expected param_string arm");
        };
        assert_eq!(ps.default_value.as_deref(), Some("a"));
        assert_eq!(ps.enum_values.len(), 2);
        assert_eq!(ps.enum_values[0].value, "a");
    }

    #[test]
    fn param_definition_to_proto_keeps_a_radio_enum_control() {
        use web::manifest_param_definition::Kind;
        let p: ParamDefinition = serde_json::from_value(serde_json::json!({
            "name": "Style",
            "type": "string",
            "enum_values": [{ "value": "a", "label": "A" }],
            "enum_control": "radio",
            "default_value": "a",
        }))
        .expect("BUG: the param parses");
        let Some(Kind::ParamString(ps)) = param_definition_to_proto("style", &p).kind else {
            panic!("BUG: expected param_string arm");
        };
        assert_eq!(ps.enum_control, Some(web::EnumControl::Radio.into()));
    }

    #[test]
    fn scalar_field_to_proto_maps_each_kind_to_its_arm() {
        use bmc_widget_manifest::ParamKey;
        use web::manifest_param_definition::Kind;
        let fields: IndexMap<ParamKey, ScalarField> = serde_json::from_value(serde_json::json!({
            "s": { "name": "S", "type": "string" },
            "d": { "name": "D", "type": "double" },
            "i": { "name": "I", "type": "integer" },
            "b": { "name": "B", "type": "boolean" },
            "t": { "name": "T", "type": "timezone" },
            "f": { "name": "F", "type": "file", "format": "image", "optional": true },
        }))
        .expect("BUG: the fields parse");
        let arms: BTreeMap<_, _> = fields
            .iter()
            .map(|(key, field)| {
                let arm = match scalar_field_to_proto(key.as_str(), field).kind {
                    Some(Kind::ParamString(_)) => "string",
                    Some(Kind::ParamDouble(_)) => "double",
                    Some(Kind::ParamInteger(_)) => "integer",
                    Some(Kind::ParamBoolean(_)) => "boolean",
                    Some(Kind::ParamTimezone(_)) => "timezone",
                    Some(Kind::ParamFile(_)) => "file",
                    other @ (Some(Kind::ParamArray(_)) | None) => {
                        panic!("BUG: {key:?} reached the web as {other:?}")
                    }
                };
                (key.as_str(), arm)
            })
            .collect();
        assert_eq!(
            arms,
            BTreeMap::from([
                ("b", "boolean"),
                ("d", "double"),
                ("f", "file"),
                ("i", "integer"),
                ("s", "string"),
                ("t", "timezone"),
            ])
        );
    }

    #[test]
    fn param_definition_to_proto_double() {
        use bmc_widget_manifest::{ParamDefinition, ParamKind};
        use web::manifest_param_definition::Kind;
        let p = ParamDefinition {
            name: "Brightness".into(),
            description: Some("Brightness level".into()),
            is_optional: false,
            kind: ParamKind::Double(DoubleParam {
                min: Some(0.0),
                max: Some(1.0),
                step: Some(0.1),
                unit: Some("%".into()),
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0.5),
                placeholder: Some("e.g. 0.5".into()),
            }),
        };
        let proto = param_definition_to_proto("brightness", &p);
        assert_eq!(proto.key, "brightness");
        let Some(Kind::ParamDouble(pd)) = proto.kind else {
            panic!("BUG: expected param_double arm");
        };
        assert_eq!(pd.default_value, Some(0.5));
        assert_eq!(pd.min, Some(0.0));
        assert_eq!(pd.max, Some(1.0));
        assert_eq!(pd.step, Some(0.1));
        assert_eq!(pd.placeholder.as_deref(), Some("e.g. 0.5"));
        assert_eq!(pd.unit.as_deref(), Some("%"));
    }

    #[test]
    fn param_definition_to_proto_integer() {
        use bmc_widget_manifest::{ParamDefinition, ParamKind};
        use web::manifest_param_definition::Kind;
        let p = ParamDefinition {
            name: "Count".into(),
            description: None,
            is_optional: false,
            kind: ParamKind::Integer(IntegerParam {
                min: Some(0),
                max: Some(10),
                step: Some(1),
                unit: Some("s".into()),
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(5),
                placeholder: Some("e.g. 5".into()),
            }),
        };
        let proto = param_definition_to_proto("count", &p);
        assert_eq!(proto.key, "count");
        let Some(Kind::ParamInteger(pi)) = proto.kind else {
            panic!("BUG: expected param_integer arm");
        };
        assert_eq!(pi.default_value, Some(5));
        assert_eq!(pi.min, Some(0));
        assert_eq!(pi.max, Some(10));
        assert_eq!(pi.step, Some(1));
        assert_eq!(pi.placeholder.as_deref(), Some("e.g. 5"));
        assert_eq!(pi.unit.as_deref(), Some("s"));
    }

    #[test]
    fn param_definition_to_proto_boolean() {
        use bmc_widget_manifest::{ParamDefinition, ParamKind};
        use web::manifest_param_definition::Kind;
        let p = ParamDefinition {
            name: "Show seconds".into(),
            description: None,
            is_optional: false,
            kind: ParamKind::Boolean(BooleanParam {
                default_value: Some(true),
            }),
        };
        let proto = param_definition_to_proto("show-seconds", &p);
        assert_eq!(proto.key, "show-seconds");
        let Some(Kind::ParamBoolean(pb)) = proto.kind else {
            panic!("BUG: expected param_boolean arm");
        };
        assert_eq!(pb.default_value, Some(true));
    }

    #[test]
    fn param_definition_to_proto_timezone() {
        use bmc_widget_manifest::{ParamDefinition, ParamKind};
        use web::manifest_param_definition::Kind;
        let p = ParamDefinition {
            name: "Timezone".into(),
            description: None,
            is_optional: false,
            kind: ParamKind::Timezone(TimezoneParam {
                default_value: Some("Europe/Prague".into()),
                placeholder: Some("e.g. Europe/Prague".into()),
            }),
        };
        let proto = param_definition_to_proto("tz", &p);
        assert_eq!(proto.key, "tz");
        let Some(Kind::ParamTimezone(pt)) = proto.kind else {
            panic!("BUG: expected param_timezone arm");
        };
        assert_eq!(pt.default_value.as_deref(), Some("Europe/Prague"));
        assert_eq!(pt.placeholder.as_deref(), Some("e.g. Europe/Prague"));
    }

    #[test]
    fn unique_keys_reach_the_wire_as_keys() {
        let key: bmc_widget_manifest::ParamKey =
            serde_json::from_value(serde_json::json!("label")).expect("BUG: a valid param key");
        let rows = ListItems::Object {
            object: ObjectParam {
                fields: IndexMap::new(),
            },
            unique: RowUniqueness::By(vec![key]),
        };
        assert_eq!(
            unique_items_to_proto(&rows),
            Some(web::param_array::UniqueItems::By(web::UniqueKeys {
                keys: vec!["label".to_owned()],
            })),
        );
    }

    #[test]
    fn param_definition_to_proto_array() {
        use bmc_widget_manifest::{ParamDefinition, ParamValue};
        use web::array_item_kind::Kind as ItemKindProto;
        use web::manifest_param_definition::Kind;
        let p = ParamDefinition {
            name: "Symbols".into(),
            description: None,
            is_optional: false,
            kind: ParamKind::Array(ArrayParam {
                items: ListItems::Scalar {
                    kind: ScalarKind::String(StringParam {
                        format: None,
                        min_length: Some(1),
                        max_length: Some(10),
                        enum_values: vec![],
                        enum_control: EnumControl::Dropdown,
                        default_value: Some("BTC".into()),
                        placeholder: Some("e.g. BTC or AAPL".into()),
                    }),
                    unique: true,
                },
                min_items: 1,
                max_items: 8,
                default_value: vec![ParamValue::String("NVDA".into())],
            }),
        };
        let proto = param_definition_to_proto("symbols", &p);
        let Some(Kind::ParamArray(pa)) = proto.kind else {
            panic!("BUG: expected param_array arm");
        };
        assert_eq!((pa.min_items, pa.max_items), (1, 8));
        assert_eq!(
            pa.unique_items,
            Some(web::param_array::UniqueItems::Whole(Empty::default()))
        );
        assert_eq!(pa.default_value, [string_value("NVDA")]);
        let Some(ItemKindProto::ParamString(item)) = pa.items.into_option().and_then(|i| i.kind)
        else {
            panic!("BUG: expected a param_string item kind");
        };
        assert_eq!(item.default_value.as_deref(), Some("BTC"));
        assert_eq!(item.placeholder.as_deref(), Some("e.g. BTC or AAPL"));
        assert_eq!((item.min_length, item.max_length), (Some(1), Some(10)));
    }

    fn scene_with_widget(
        widget_uid: uuid::Uuid,
        params: BTreeMap<bmc_widget_manifest::ParamKey, bmc_widget_manifest::ParamValue>,
    ) -> crate::scene::Scene {
        crate::scene::Scene::fullscreen(widget_uid, params)
    }

    fn proto_scene_first_widget(proto: &web::Scene) -> &web::Widget {
        match proto.kind.as_ref().expect("BUG: kind") {
            web::scene::Kind::Fullscreen(f) => f.widget.as_option().expect("BUG: widget"),
            web::scene::Kind::Combined(c) => c.widgets.first().expect("BUG: widget"),
        }
    }

    fn accounts_of(ids: &[&str]) -> IndexMap<AccountId, Account> {
        ids.iter()
            .map(|id| {
                let id = AccountId::from_str(id).expect("BUG: non-empty id");
                let account = Account {
                    id: id.clone(),
                    type_id: credential::BuiltinType::GenericToken.id().to_owned(),
                    name: "Token".to_owned(),
                    field_values: IndexMap::new(),
                    allow_hosts: Vec::new(),
                    created_at: chrono::Utc::now(),
                };
                (id, account)
            })
            .collect()
    }

    fn scene_bound_to(account: &str) -> scene::Scene {
        let mut scene = scene_with_widget(uuid::Uuid::new_v4(), BTreeMap::new());
        let slot = CredentialKey::try_new("pool".to_owned()).expect("BUG: valid key");
        let id = AccountId::from_str(account).expect("BUG: non-empty id");
        for widget in scene.widgets.values_mut() {
            widget.credential_bindings.insert(slot.clone(), id.clone());
        }

        scene
    }

    fn proto_bindings(proto: &web::Scene) -> BTreeMap<String, String> {
        proto_scene_first_widget(proto)
            .config
            .as_option()
            .expect("BUG: config")
            .credential_bindings
            .as_option()
            .expect("BUG: bindings")
            .bindings
            .iter()
            .map(|(key, id)| (key.clone(), id.clone()))
            .collect()
    }

    #[test]
    fn scene_to_proto_emits_a_binding_whose_account_exists() {
        let proto = scene_to_proto(&scene_bound_to("acct-1"), &accounts_of(&["acct-1"]));

        assert_eq!(proto_bindings(&proto)["pool"], "acct-1");
    }

    #[test]
    fn scene_to_proto_omits_a_binding_whose_account_is_gone() {
        let proto = scene_to_proto(&scene_bound_to("acct-1"), &accounts_of(&[]));

        assert!(
            proto_bindings(&proto).is_empty(),
            "the editor must not be handed an id it would then fail to save"
        );
    }

    #[test]
    fn widget_info_to_proto_emits_declared_credential_slots() {
        use std::str::FromStr as _;

        let uid = uuid::Uuid::new_v4();
        let pool_type = credential::BuiltinType::BraiinsPool.id();
        let json = format!(
            r#"{{
                "uid": "{uid}",
                "version": "1.0.0",
                "name": "T",
                "description": "T",
                "binary": "bin/test",
                "credentials": {{
                    "pool": {{"type": "{pool_type}", "label": "Pool", "required": true}}
                }},
                "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}]
            }}"#
        );
        let info = crate::widget::WidgetInfo::for_test(
            bmc_widget_manifest::Manifest::from_str(&json).expect("BUG: valid manifest"),
            std::path::PathBuf::from("/w"),
            std::path::PathBuf::from("/w/bin/test"),
            None,
        );

        let slots = widget_info_to_proto(&info, &bmc100_platform_descriptor()).credentials;

        assert_eq!(
            slots,
            vec![web::CredentialSlotDefinition {
                key: "pool".to_owned(),
                type_id: credential::BuiltinType::BraiinsPool.id().to_owned(),
                label: "Pool".to_owned(),
                description: None,
                required: true,
            }]
        );
    }

    #[test]
    fn scene_to_proto_emits_typed_params_directly() {
        use bmc_widget_manifest::{ParamKey, ParamValue as PV};
        use web::field_value::Kind as VK;

        let widget_uid = uuid::Uuid::new_v4();
        let key = ParamKey::try_new("x".to_owned()).expect("BUG: valid key");
        let params: BTreeMap<ParamKey, PV> = [(key, PV::Integer(5))].into_iter().collect();

        let scene = scene_with_widget(widget_uid, params);
        let proto = scene_to_proto(&scene, &IndexMap::new());
        let widget = proto_scene_first_widget(&proto);
        let config = widget.config.as_option().expect("BUG: config");
        let params = config.params.as_option().expect("BUG: params");
        assert!(matches!(params.fields["x"].kind, Some(VK::IntegerValue(5))));
    }

    #[test]
    fn scene_to_proto_emits_each_param_value_arm() {
        use bmc_widget_manifest::{ParamKey, ParamValue as PV};
        use web::field_value::Kind as VK;

        let widget_uid = uuid::Uuid::new_v4();
        let key = |k: &str| ParamKey::try_new(k.to_owned()).expect("BUG: valid key");
        let params: BTreeMap<ParamKey, PV> = [
            (key("s"), PV::String("hi".into())),
            (key("i"), PV::Integer(7)),
            (key("d"), PV::Double(0.25)),
            (key("b"), PV::Boolean(true)),
            (key("n"), PV::Null),
        ]
        .into_iter()
        .collect();

        let scene = scene_with_widget(widget_uid, params);
        let proto = scene_to_proto(&scene, &IndexMap::new());
        let widget = proto_scene_first_widget(&proto);
        let fields = &widget
            .config
            .as_option()
            .expect("BUG: config")
            .params
            .as_option()
            .expect("BUG: params")
            .fields;
        assert!(matches!(fields["s"].kind, Some(VK::StringValue(_))));
        assert!(matches!(fields["i"].kind, Some(VK::IntegerValue(7))));
        assert!(matches!(fields["d"].kind, Some(VK::DoubleValue(_))));
        assert!(matches!(fields["b"].kind, Some(VK::BooleanValue(true))));
        assert!(matches!(fields["n"].kind, Some(VK::NullValue(_))));
    }

    #[test]
    fn set_scene_cycling_rejects_unspecified_transition() {
        let req = web::SetSceneCyclingRequest {
            scene_cycling: web::SceneCycling {
                automatic_cycling_enabled: false,
                automatic_cycling_default_duration_sec: 30,
                transition: web::SceneCyclingTransition::Unspecified.into(),
            }
            .into(),
        };
        let err = parse_scene_cycling_transition(
            req.scene_cycling
                .as_option()
                .expect("BUG: cycling set above")
                .transition,
        )
        .expect_err("BUG: must reject unspecified transition");
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(
            err.message
                .as_deref()
                .unwrap_or_default()
                .contains("transition"),
            "message should name the field: {err:?}"
        );
    }

    #[test]
    fn set_scene_cycling_rejects_unknown_transition_int() {
        let err = parse_scene_cycling_transition(EnumValue::Unknown(9999))
            .expect_err("BUG: must reject unknown transition int");
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(
            err.message.as_deref(),
            Some("This device does not support that transition effect."),
            "an unknown transition is not read as an unset one"
        );
    }

    #[test]
    fn set_scene_cycling_accepts_slide_fade_and_none() {
        assert_eq!(
            parse_scene_cycling_transition(web::SceneCyclingTransition::Slide.into())
                .expect("BUG: Slide must parse"),
            SceneCyclingTransition::Slide,
        );
        assert_eq!(
            parse_scene_cycling_transition(web::SceneCyclingTransition::Fade.into())
                .expect("BUG: Fade must parse"),
            SceneCyclingTransition::Fade,
        );
        assert_eq!(
            parse_scene_cycling_transition(web::SceneCyclingTransition::None.into())
                .expect("BUG: None must parse"),
            SceneCyclingTransition::None,
        );
    }

    #[tokio::test]
    async fn set_scene_cycling_persists_and_applies_compositor_config() {
        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let config_path = tmp.path().join("bmc-config.json");
        let config_handle = Arc::new(RwLock::new(
            ConfigHandle::init(
                config_path,
                crate::config::ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
            )
            .await
            .0,
        ));
        let widget_manager = crate::widget::WidgetManager::init(Vec::new(), false).await;
        let widget_registry = widget_manager.registry();
        let compositor = Arc::new(RecordingCompositor::default());
        let compositor_for_coordinator: Arc<dyn crate::compositor::Compositor> = compositor.clone();
        let capabilities = bmc100_caps(None);
        let coordinator = Arc::new(Coordinator::new(
            widget_manager,
            compositor_for_coordinator,
            Some("test-display".to_owned()),
            Arc::clone(&widget_registry),
            capabilities,
            empty_secret_store().await,
            empty_upload_store(),
        ));
        let (led_tx, _led_rx) = tokio::sync::mpsc::channel(16);
        let led_coordinator = crate::led_coordinator::spawn_led_coordinator(led_tx);
        let service = SceneManagementService::new(
            widget_registry,
            Arc::clone(&config_handle),
            empty_secret_store().await,
            coordinator,
            capabilities,
            led_coordinator,
            empty_upload_store(),
        );

        let request = web::SetSceneCyclingRequest {
            scene_cycling: web::SceneCycling {
                automatic_cycling_enabled: false,
                automatic_cycling_default_duration_sec: 12,
                transition: web::SceneCyclingTransition::Slide.into(),
            }
            .into(),
        };

        set_scene_cycling(&service, request)
            .await
            .expect("BUG: valid scene cycling request must be accepted");

        let persisted = config_handle.read().await.scene_cycling();
        assert!(!persisted.automatic_cycling_enabled);
        assert_eq!(
            persisted.automatic_cycling_default_duration,
            Duration::from_secs(12),
        );
        assert_eq!(persisted.transition, SceneCyclingTransition::Slide);

        let applied = compositor
            .scene_cycling_configs
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned");
        assert_eq!(applied.len(), 1);
        let applied = applied.first().expect("BUG: length asserted above");
        assert!(!applied.automatic_cycling_enabled);
        assert_eq!(
            applied.automatic_cycling_default_duration,
            Duration::from_secs(12),
        );
        assert_eq!(applied.transition, SceneCyclingTransition::Slide);
    }

    #[tokio::test]
    async fn set_scene_cycling_rejects_duration_below_minimum() {
        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let config_path = tmp.path().join("bmc-config.json");
        let config_handle = Arc::new(RwLock::new(
            ConfigHandle::init(
                config_path,
                crate::config::ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
            )
            .await
            .0,
        ));
        let widget_manager = crate::widget::WidgetManager::init(Vec::new(), false).await;
        let widget_registry = widget_manager.registry();
        let compositor = Arc::new(RecordingCompositor::default());
        let compositor_for_coordinator: Arc<dyn crate::compositor::Compositor> = compositor.clone();
        let capabilities = bmc100_caps(None);
        let coordinator = Arc::new(Coordinator::new(
            widget_manager,
            compositor_for_coordinator,
            Some("test-display".to_owned()),
            Arc::clone(&widget_registry),
            capabilities,
            empty_secret_store().await,
            empty_upload_store(),
        ));
        let (led_tx, _led_rx) = tokio::sync::mpsc::channel(16);
        let led_coordinator = crate::led_coordinator::spawn_led_coordinator(led_tx);
        let service = SceneManagementService::new(
            widget_registry,
            Arc::clone(&config_handle),
            empty_secret_store().await,
            coordinator,
            capabilities,
            led_coordinator,
            empty_upload_store(),
        );

        let below_minimum =
            u32::try_from((scene::Scene::MIN_CYCLE_DURATION.as_secs()).saturating_sub(1))
                .expect("BUG: minimum cycle duration fits in u32");
        let status = set_scene_cycling(
            &service,
            web::SetSceneCyclingRequest {
                scene_cycling: web::SceneCycling {
                    automatic_cycling_enabled: true,
                    automatic_cycling_default_duration_sec: below_minimum,
                    transition: web::SceneCyclingTransition::Slide.into(),
                }
                .into(),
            },
        )
        .await
        .expect_err("BUG: sub-minimum duration must be rejected");
        assert_eq!(status.code, ErrorCode::InvalidArgument);
    }

    #[tokio::test]
    async fn update_scene_rejects_cycle_duration_below_minimum() {
        let widget_type_id = uuid::Uuid::new_v4();
        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let config_path = tmp.path().join("bmc-config.json");
        let config_handle = Arc::new(RwLock::new(
            ConfigHandle::init(
                config_path,
                crate::config::ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
            )
            .await
            .0,
        ));
        let scene = scene::Scene::fullscreen(widget_type_id, BTreeMap::new());
        let scene_id = scene.id;
        {
            let mut config = config_handle.write().await;
            config.scenes_mut().clear();
            config.scenes_mut().insert(scene.id, scene);
        }

        let widget_manager = crate::widget::WidgetManager::init(Vec::new(), false).await;
        let widget_registry = widget_manager.registry();
        let compositor = Arc::new(RecordingCompositor::default());
        let compositor_for_coordinator: Arc<dyn crate::compositor::Compositor> = compositor.clone();
        let capabilities = bmc100_caps(None);
        let coordinator = Arc::new(Coordinator::new(
            widget_manager,
            compositor_for_coordinator,
            Some("test-display".to_owned()),
            Arc::clone(&widget_registry),
            capabilities,
            empty_secret_store().await,
            empty_upload_store(),
        ));
        let (led_tx, _led_rx) = tokio::sync::mpsc::channel(16);
        let led_coordinator = crate::led_coordinator::spawn_led_coordinator(led_tx);
        let service = SceneManagementService::new(
            widget_registry,
            Arc::clone(&config_handle),
            empty_secret_store().await,
            coordinator,
            capabilities,
            led_coordinator,
            empty_upload_store(),
        );

        let below_minimum =
            u32::try_from((scene::Scene::MIN_CYCLE_DURATION.as_secs()).saturating_sub(1))
                .expect("BUG: minimum cycle duration fits in u32");
        let status = update_scene(
            &service,
            web::UpdateSceneRequest {
                id: scene_id.to_string(),
                enabled: true,
                cycle_duration_sec: Some(below_minimum),
            },
        )
        .await
        .expect_err("BUG: sub-minimum cycle duration must be rejected");
        assert_eq!(status.code, ErrorCode::InvalidArgument);
    }

    #[tokio::test]
    async fn refresh_compositor_scenes_pins_single_scene_during_preview() {
        let widget_type_id = uuid::Uuid::new_v4();
        let manifest = bmc_widget_manifest::Manifest {
            uid: widget_type_id,
            version: semver::Version::new(1, 0, 0),
            name: "test-widget".to_owned(),
            subname: None,
            description: "Test widget".to_owned(),
            config_help: None,
            author: None,
            binary: std::path::PathBuf::from("bin/widget"),
            icon: None,
            category: bmc_widget_manifest::WidgetCategory::Misc,
            settings: vec![],
            supported_viewports: vec![bmc_widget_manifest::WidgetViewportConstraint {
                viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
                min_width: Some(1_280),
                max_width: Some(1_280),
                min_height: Some(480),
                max_height: Some(480),
                min_dpi: None,
                max_dpi: None,
            }],
            params: indexmap::IndexMap::new(),
            credentials: indexmap::IndexMap::new(),
            programs: bmc_widget_manifest::Programs::default(),
        };
        let widget_registry = Arc::new(WidgetRegistry::new(vec![
            crate::widget::WidgetInfo::for_test(
                manifest,
                std::path::PathBuf::from("/test/widgets/test-widget"),
                std::path::PathBuf::from("/test/widgets/test-widget/bin/widget"),
                None,
            ),
        ]));

        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let config_path = tmp.path().join("bmc-config.json");
        let config_handle = Arc::new(RwLock::new(
            ConfigHandle::init(
                config_path,
                crate::config::ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
            )
            .await
            .0,
        ));

        // Two enabled, supported scenes — without a preview both must cycle.
        let scene_a = scene::Scene::fullscreen(widget_type_id, BTreeMap::new());
        let scene_b = scene::Scene::fullscreen(widget_type_id, BTreeMap::new());
        let preview_id = scene_a.id;
        {
            let mut config = config_handle.write().await;
            config.scenes_mut().clear();
            config.scenes_mut().insert(scene_a.id, scene_a);
            config.scenes_mut().insert(scene_b.id, scene_b);
        }

        let widget_manager = crate::widget::WidgetManager::init(Vec::new(), false).await;
        let compositor = Arc::new(RecordingCompositor::default());
        let compositor_for_coordinator: Arc<dyn crate::compositor::Compositor> = compositor.clone();
        let capabilities = bmc100_caps(None);
        let coordinator = Arc::new(Coordinator::new(
            widget_manager,
            compositor_for_coordinator,
            Some("test-display".to_owned()),
            Arc::clone(&widget_registry),
            capabilities,
            empty_secret_store().await,
            empty_upload_store(),
        ));
        let (led_tx, _led_rx) = tokio::sync::mpsc::channel(16);
        let led_coordinator = crate::led_coordinator::spawn_led_coordinator(led_tx);
        let service = SceneManagementService::new(
            widget_registry,
            Arc::clone(&config_handle),
            empty_secret_store().await,
            coordinator,
            capabilities,
            led_coordinator,
            empty_upload_store(),
        );

        service.refresh_compositor_scenes().await;
        {
            let lists = compositor
                .scene_cycling_lists
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned");
            let last = lists.last().expect("BUG: refresh must push a cycling list");
            assert_eq!(last.len(), 2, "without a preview both scenes must cycle");
        }

        *service.preview_scene_id.lock().await = Some(preview_id);
        service.refresh_compositor_scenes().await;
        {
            let lists = compositor
                .scene_cycling_lists
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned");
            let last = lists.last().expect("BUG: preview must push a cycling list");
            assert_eq!(
                last.len(),
                1,
                "a held preview must pin exactly one scene so cycling cannot move off it",
            );
        }
    }

    #[test]
    fn parse_widget_size_unspecified_asks_for_a_size() {
        let mut v = FieldViolations::new();
        let result = parse_widget_size(web::WidgetSize::Unspecified.into(), "size", &mut v);
        assert!(result.is_none());
        let violations: Vec<FieldViolation> = v.into();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "size");
        assert_eq!(violations[0].description, "Choose a widget size");
    }

    #[test]
    fn parse_widget_size_unknown_int_is_not_read_as_unset() {
        let mut v = FieldViolations::new();
        let result = parse_widget_size(EnumValue::Unknown(9999), "size", &mut v);
        assert!(result.is_none());
        let violations: Vec<FieldViolation> = v.into();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "size");
        assert_eq!(
            violations[0].description,
            "This device does not support that size."
        );
    }

    fn first_violation_desc(
        manifest: &bmc_widget_manifest::Manifest,
        params: &web::FieldValues,
    ) -> String {
        let violations = validate_widget_params(manifest, params, ValidateMode::Add)
            .expect_err("BUG: expected at least one violation");
        let v: Vec<FieldViolation> = violations.into();
        assert_eq!(v.len(), 1, "expected exactly one violation");
        v.into_iter()
            .next()
            .expect("BUG: vec checked non-empty")
            .description
    }

    #[test]
    fn validate_widget_params_message_string_type_mismatch() {
        let manifest = single_param_manifest(
            "color",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some("red".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("color", double_value(1.0));
        assert_eq!(first_violation_desc(&manifest, &params), "Must be text");
    }

    #[test]
    fn validate_widget_params_message_integer_type_mismatch() {
        let manifest = single_param_manifest(
            "count",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("count", string_value("abc"));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be a whole number",
        );
    }

    #[test]
    fn validate_widget_params_message_double_type_mismatch() {
        let manifest = single_param_manifest(
            "ratio",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0.5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("ratio", string_value("abc"));
        assert_eq!(first_violation_desc(&manifest, &params), "Must be a number",);
    }

    #[test]
    fn validate_widget_params_message_boolean_type_mismatch() {
        let manifest = single_param_manifest(
            "flag",
            bmc_widget_manifest::ParamKind::Boolean(BooleanParam {
                default_value: Some(false),
            }),
            false,
        );
        let params = fields_one("flag", string_value("yes"));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be true or false",
        );
    }

    #[test]
    fn validate_widget_params_message_timezone_type_mismatch() {
        let manifest = single_param_manifest(
            "tz",
            bmc_widget_manifest::ParamKind::Timezone(TimezoneParam {
                default_value: None,
                placeholder: None,
            }),
            true,
        );
        let params = fields_one("tz", integer_value(0));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be a timezone",
        );
    }

    #[test]
    fn validate_widget_params_message_integer_below_min() {
        let manifest = single_param_manifest(
            "n",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: Some(5),
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("n", integer_value(4));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be at least 5",
        );
    }

    #[test]
    fn validate_widget_params_message_integer_above_max() {
        let manifest = single_param_manifest(
            "n",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: None,
                max: Some(10),
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("n", integer_value(11));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be at most 10",
        );
    }

    #[test]
    fn validate_widget_params_message_double_not_finite() {
        let manifest = single_param_manifest(
            "v",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(1.0),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("v", double_value(f64::NAN));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be a finite number",
        );
    }

    #[test]
    fn validate_widget_params_message_double_below_min() {
        let manifest = single_param_manifest(
            "ratio",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: Some(0.0),
                max: Some(1.0),
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0.5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("ratio", double_value(-0.1));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be at least 0",
        );
    }

    #[test]
    fn validate_widget_params_message_double_above_max() {
        let manifest = single_param_manifest(
            "ratio",
            bmc_widget_manifest::ParamKind::Double(DoubleParam {
                min: Some(0.0),
                max: Some(1.0),
                step: None,
                unit: None,
                enum_values: vec![],
                enum_control: EnumControl::Dropdown,
                default_value: Some(0.5),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("ratio", double_value(1.5));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be at most 1",
        );
    }

    #[test]
    fn validate_widget_params_message_enum_string_mismatch() {
        let manifest = single_param_manifest(
            "style",
            bmc_widget_manifest::ParamKind::String(StringParam {
                format: None,
                min_length: None,
                max_length: None,
                enum_values: vec![bmc_widget_manifest::StringOption {
                    value: "dark".into(),
                    label: "Dark".into(),
                }],
                enum_control: EnumControl::Dropdown,
                default_value: Some("dark".into()),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("style", string_value("solarized"));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be one of the listed options",
        );
    }

    #[test]
    fn validate_widget_params_message_enum_integer_mismatch() {
        let manifest = single_param_manifest(
            "level",
            bmc_widget_manifest::ParamKind::Integer(IntegerParam {
                min: None,
                max: None,
                step: None,
                unit: None,
                enum_values: vec![bmc_widget_manifest::IntegerOption {
                    value: 1,
                    label: "One".into(),
                }],
                enum_control: EnumControl::Dropdown,
                default_value: Some(1),
                placeholder: None,
            }),
            false,
        );
        let params = fields_one("level", integer_value(99));
        assert_eq!(
            first_violation_desc(&manifest, &params),
            "Must be one of the listed options",
        );
    }

    #[test]
    fn widget_size_maps_to_internal_placement() {
        assert_eq!(
            scene::WidgetPlacement::try_from(web::WidgetSize::Small),
            Ok(scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 1,
                rows: 1
            }))
        );
        assert_eq!(
            scene::WidgetPlacement::try_from(web::WidgetSize::Medium),
            Ok(scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 1
            }))
        );
        assert_eq!(
            scene::WidgetPlacement::try_from(web::WidgetSize::Large),
            Ok(scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 2
            }))
        );
        assert_eq!(
            scene::WidgetPlacement::try_from(web::WidgetSize::Full),
            Ok(scene::WidgetPlacement::Fullscreen)
        );
        assert!(scene::WidgetPlacement::try_from(web::WidgetSize::Unspecified).is_err());
    }

    #[test]
    fn internal_placement_maps_to_frontend_size_label() {
        assert_eq!(
            web::WidgetSize::try_from(&scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 1,
                rows: 1
            })),
            Ok(web::WidgetSize::Small)
        );
        assert_eq!(
            web::WidgetSize::try_from(&scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 1
            })),
            Ok(web::WidgetSize::Medium)
        );
        assert_eq!(
            web::WidgetSize::try_from(&scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 2
            })),
            Ok(web::WidgetSize::Large)
        );
        assert_eq!(
            web::WidgetSize::try_from(&scene::WidgetPlacement::Fullscreen),
            Ok(web::WidgetSize::Full)
        );
        assert!(
            web::WidgetSize::try_from(&scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 3,
                rows: 1
            }))
            .is_err()
        );
    }

    #[test]
    fn platform_descriptor_maps_fullscreen_size() {
        let desc = bmc100_platform_descriptor()
            .descriptor_for_placement(&scene::WidgetPlacement::Fullscreen)
            .expect("BUG: fullscreen must derive");
        assert_eq!(desc, bmc100_platform_descriptor().fullscreen);
    }

    #[test]
    fn platform_descriptor_maps_bmc100_slot_sizes() {
        let desc = bmc100_platform_descriptor()
            .descriptor_for_size(web::WidgetSize::Large)
            .expect("BUG: large must derive");
        assert_eq!(desc.width, 638);
        assert_eq!(desc.height, 480);
    }

    #[test]
    fn platform_descriptor_rejects_unknown_slot_span() {
        assert!(
            bmc100_platform_descriptor()
                .descriptor_for_placement(&scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                    columns: 3,
                    rows: 1
                }))
                .is_none()
        );
    }

    #[test]
    fn manifest_supported_sizes_are_calculated_from_constraints() {
        let constraints = vec![bmc_widget_manifest::WidgetViewportConstraint {
            viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
            min_width: Some(638),
            max_width: Some(638),
            min_height: Some(480),
            max_height: Some(480),
            min_dpi: None,
            max_dpi: None,
        }];
        assert_eq!(
            supported_sizes_for_constraints(&bmc100_platform_descriptor(), &constraints),
            vec![web::WidgetSize::Large]
        );
    }

    #[test]
    fn bmc100_slot_size_requires_exact_descriptor_match() {
        let constraints = vec![bmc_widget_manifest::WidgetViewportConstraint {
            viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
            min_width: Some(638),
            max_width: Some(638),
            min_height: Some(480),
            max_height: Some(480),
            min_dpi: Some(2),
            max_dpi: Some(2),
        }];
        assert!(
            !supported_sizes_for_constraints(&bmc100_platform_descriptor(), &constraints)
                .contains(&web::WidgetSize::Large)
        );
    }

    #[test]
    fn supported_sizes_include_fullscreen_when_full_descriptor_matches() {
        let constraints = vec![bmc_widget_manifest::WidgetViewportConstraint {
            viewport_shape: bmc_widget_manifest::ViewportShape::Rectangular,
            min_width: Some(1280),
            max_width: Some(1280),
            min_height: Some(480),
            max_height: Some(480),
            min_dpi: None,
            max_dpi: None,
        }];
        assert_eq!(
            supported_sizes_for_constraints(&bmc100_platform_descriptor(), &constraints),
            vec![web::WidgetSize::Full]
        );
    }

    use crate::compositor::{DisplayInfo, DisplayShape, HardwareCapabilities, SlotGrid};

    fn caps_with(
        grid: Option<SlotGrid>,
        display_shape: DisplayShape,
        width: u32,
        height: u32,
    ) -> HardwareCapabilities {
        HardwareCapabilities {
            display: DisplayInfo {
                width,
                height,
                shape: display_shape,
                dpi: 1,
            },
            slot_grid: grid,
            ..bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100)
                .capabilities()
        }
    }

    fn bmc100_caps(grid: Option<SlotGrid>) -> HardwareCapabilities {
        caps_with(grid, DisplayShape::Rectangular, 1_280, 480)
    }

    #[test]
    fn reject_combined_without_slot_grid_errors() {
        let err = reject_combined_when_no_slot_grid(&bmc100_caps(None))
            .expect_err("BUG: must reject combined ops without a slot grid");
        assert_eq!(err.code, ErrorCode::FailedPrecondition);
    }

    #[test]
    fn reject_combined_with_slot_grid_passes() {
        assert!(
            reject_combined_when_no_slot_grid(&bmc100_caps(Some(SlotGrid {
                columns: 4,
                rows: 2
            })))
            .is_ok()
        );
    }

    #[test]
    fn widget_viewport_shape_from_caps_rectangular() {
        let caps = caps_with(None, DisplayShape::Rectangular, 320, 240);
        assert_eq!(
            widget_viewport_shape_from_caps(&caps),
            bmc_widget_manifest::ViewportShape::Rectangular,
        );
    }

    #[test]
    fn widget_viewport_shape_from_caps_round() {
        let caps = caps_with(None, DisplayShape::Round, 480, 480);
        assert_eq!(
            widget_viewport_shape_from_caps(&caps),
            bmc_widget_manifest::ViewportShape::Round,
        );
    }

    #[test]
    fn stamp_widget_viewport_shape_updates_fullscreen_scene_widget() {
        let caps = caps_with(None, DisplayShape::Round, 480, 480);
        let mut scene = scene::Scene::fullscreen(Uuid::new_v4(), BTreeMap::new());
        let widget = scene
            .widgets
            .values_mut()
            .next()
            .expect("BUG: Scene::fullscreen always contains one widget");
        stamp_widget_viewport_shape_from_caps(widget, &caps);
        assert_eq!(
            widget.viewport_shape,
            bmc_widget_manifest::ViewportShape::Round,
        );
    }

    #[test]
    fn supported_sizes_use_fullscreen_descriptor_from_capabilities() {
        let caps = caps_with(None, DisplayShape::Round, 480, 480);
        let constraints = vec![bmc_widget_manifest::WidgetViewportConstraint {
            viewport_shape: bmc_widget_manifest::ViewportShape::Round,
            min_width: Some(480),
            max_width: Some(480),
            min_height: Some(480),
            max_height: Some(480),
            min_dpi: None,
            max_dpi: None,
        }];
        let platform = PlatformDescriptor::from(&caps);
        assert_eq!(
            supported_sizes_for_constraints(&platform, &constraints),
            vec![web::WidgetSize::Full]
        );
    }

    #[test]
    fn slot_sizes_present_when_slot_grid_present() {
        let caps = bmc100_caps(Some(SlotGrid {
            columns: 4,
            rows: 2,
        }));
        let platform = PlatformDescriptor::from(&caps);
        assert!(
            !platform.slot_sizes.is_empty(),
            "slot_grid present → slot sizes emitted"
        );
    }

    #[test]
    fn slot_sizes_empty_when_slot_grid_absent() {
        let caps = caps_with(None, DisplayShape::Rectangular, 320, 240);
        let platform = PlatformDescriptor::from(&caps);
        assert!(platform.slot_sizes.is_empty());
    }

    #[test]
    fn widget_info_to_proto_sets_icon_url_only_with_icon() {
        use std::str::FromStr as _;

        let uid = uuid::Uuid::new_v4();
        let json = format!(
            r#"{{
                "uid": "{uid}",
                "version": "1.0.0",
                "name": "T",
                "description": "T",
                "binary": "bin/test",
                "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}]
            }}"#
        );
        let manifest = bmc_widget_manifest::Manifest::from_str(&json).expect("BUG: valid manifest");

        let with_icon = crate::widget::WidgetInfo::for_test(
            manifest,
            std::path::PathBuf::from("/w"),
            std::path::PathBuf::from("/w/bin/test"),
            Some(std::path::PathBuf::from("/w/icon.svg")),
        );
        let proto = widget_info_to_proto(&with_icon, &bmc100_platform_descriptor());
        assert_eq!(proto.icon_url, Some(format!("/widgets/{uid}/icon")));
        assert_eq!(proto.subname, None, "no subname declared");

        let without_icon = crate::widget::WidgetInfo {
            icon_path: None,
            ..with_icon
        };
        let proto = widget_info_to_proto(&without_icon, &bmc100_platform_descriptor());
        assert_eq!(proto.icon_url, None);
    }

    #[test]
    fn widget_info_to_proto_passes_subname_through() {
        use std::str::FromStr as _;

        let json = format!(
            r#"{{
                "uid": "{}",
                "version": "1.0.0",
                "name": "T",
                "subname": "Analog",
                "description": "T",
                "binary": "bin/test",
                "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}]
            }}"#,
            uuid::Uuid::new_v4()
        );
        let info = crate::widget::WidgetInfo::for_test(
            bmc_widget_manifest::Manifest::from_str(&json).expect("BUG: valid manifest"),
            std::path::PathBuf::from("/w"),
            std::path::PathBuf::from("/w/bin/test"),
            None,
        );
        let proto = widget_info_to_proto(&info, &bmc100_platform_descriptor());
        assert_eq!(proto.subname.as_deref(), Some("Analog"));
    }

    #[test]
    fn widget_info_to_proto_maps_category() {
        use std::str::FromStr as _;

        let make = |category_line: &str| {
            let json = format!(
                r#"{{
                    "uid": "{}",
                    "version": "1.0.0",
                    "name": "T",
                    "description": "T",
                    "binary": "bin/test",
                    {category_line}
                    "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}]
                }}"#,
                uuid::Uuid::new_v4()
            );
            let info = crate::widget::WidgetInfo::for_test(
                bmc_widget_manifest::Manifest::from_str(&json).expect("BUG: valid manifest"),
                std::path::PathBuf::from("/w"),
                std::path::PathBuf::from("/w/bin/test"),
                None,
            );
            widget_info_to_proto(&info, &bmc100_platform_descriptor()).category
        };

        assert_eq!(
            make(r#""category": "space","#),
            EnumValue::Known(web::WidgetCategory::Space)
        );
        // Absent category defaults to misc through the manifest layer.
        assert_eq!(make(""), EnumValue::Known(web::WidgetCategory::Misc));
    }

    struct PreviewLifecycleFixture {
        _temp: tempfile::TempDir,
        service: Arc<SceneManagementService>,
        coordinator: Arc<Coordinator>,
        compositor: Arc<RecordingCompositor>,
        config: Arc<RwLock<ConfigHandle>>,
        scene_id: scene::SceneId,
        widget_uid: Uuid,
        account_id: AccountId,
    }

    fn write_preview_package(dir: &std::path::Path) -> Uuid {
        let package = dir.join("widget-package");
        std::fs::create_dir(&package).expect("BUG: create widget package");
        let widget_uid = Uuid::new_v4();
        std::fs::write(
            package.join("manifest.json"),
            format!(
                r#"{{"uid":"{widget_uid}","version":"1.0.0","name":"preview-test","description":"preview test","binary":"widget","supported_viewports":[{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}},{{"type":"rectangular","min_width":638,"max_width":638,"min_height":238,"max_height":238}},{{"type":"rectangular","min_width":1280,"max_width":1280,"min_height":480,"max_height":480}}],"params":{{"label":{{"name":"Label","type":"string","default_value":"old"}}}},"credentials":{{"pool":{{"type":"braiins-pool","label":"Pool","required":true}}}}}}"#
            ),
        )
        .expect("BUG: write widget manifest");
        crate::test_support::write_executable(
            &package.join("widget"),
            crate::test_support::SLEEPING_WIDGET,
        );
        widget_uid
    }

    async fn preview_lifecycle_fixture(
        enabled: bool,
        with_widget: bool,
    ) -> PreviewLifecycleFixture {
        let temp = tempfile::tempdir().expect("BUG: preview lifecycle tempdir");
        let widget_uid = write_preview_package(temp.path());

        let manager =
            crate::widget::WidgetManager::init(vec![temp.path().to_path_buf()], false).await;
        let registry = manager.registry();
        let compositor = Arc::new(RecordingCompositor::default());
        let capabilities = bmc100_caps(Some(SlotGrid {
            columns: 4,
            rows: 2,
        }));
        let (secret_store, account_id) =
            store_holding("pool-account", credential::BuiltinType::BraiinsPool.id()).await;
        let coordinator = Arc::new(Coordinator::new(
            manager,
            Arc::clone(&compositor) as Arc<dyn crate::compositor::Compositor>,
            Some("test-display".to_owned()),
            Arc::clone(&registry),
            capabilities,
            Arc::clone(&secret_store),
            empty_upload_store(),
        ));
        let config_path = temp.path().join("settings.json");
        let config = Arc::new(RwLock::new(
            ConfigHandle::init(
                config_path,
                crate::config::ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
            )
            .await
            .0,
        ));
        let mut configured = scene::Scene {
            id: scene::SceneId::generate(),
            enabled,
            cycle_duration: None,
            kind: scene::SceneKind::Combined,
            widgets: IndexMap::new(),
        };
        if with_widget {
            let label = serde_json::from_str("\"label\"").expect("BUG: valid parameter key");
            let widget = scene::Widget::new(
                widget_uid,
                [(
                    label,
                    bmc_widget_manifest::ParamValue::String("old".to_owned()),
                )]
                .into_iter()
                .collect(),
                scene::WidgetPosition { row: 0, col: 0 },
                scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                    columns: 1,
                    rows: 1,
                }),
            );
            configured.widgets.insert(widget.id, widget);
        }
        let scene_id = configured.id;
        config
            .write()
            .await
            .scenes_mut()
            .insert(scene_id, configured);
        let scenes_rx = config.read().await.subscribe_scenes_change();
        let accounts_rx = secret_store.read().await.subscribe_accounts_change();
        crate::widget::coordinator::start_credential_listener(
            Arc::clone(&coordinator),
            Arc::clone(&config),
            scenes_rx,
            accounts_rx,
            coordinator.file_tokens().subscribe(),
        );
        let (led_tx, _led_rx) = tokio::sync::mpsc::channel(16);
        let service = Arc::new(SceneManagementService::new(
            registry,
            Arc::clone(&config),
            secret_store,
            Arc::clone(&coordinator),
            capabilities,
            crate::led_coordinator::spawn_led_coordinator(led_tx),
            empty_upload_store(),
        ));
        PreviewLifecycleFixture {
            _temp: temp,
            service,
            coordinator,
            compositor,
            config,
            scene_id,
            widget_uid,
            account_id,
        }
    }

    fn widget_config(fixture: &PreviewLifecycleFixture) -> web::WidgetConfig {
        web::WidgetConfig {
            widget_uid: fixture.widget_uid.to_string(),
            params: web::FieldValues::default().into(),
            credential_bindings: web::CredentialBindings::default().into(),
        }
    }

    fn add_widget_request(fixture: &PreviewLifecycleFixture) -> web::AddWidgetRequest {
        web::AddWidgetRequest {
            scene_id: fixture.scene_id.to_string(),
            position: web::WidgetPosition::default().into(),
            size: web::WidgetSize::Small.into(),
            config: widget_config(fixture).into(),
        }
    }

    fn add_fullscreen_scene_request(
        fixture: &PreviewLifecycleFixture,
    ) -> web::AddFullscreenSceneRequest {
        web::AddFullscreenSceneRequest {
            config: widget_config(fixture).into(),
        }
    }

    async fn fill_active_widgets(fixture: &PreviewLifecycleFixture, target_count: usize) {
        let mut config = fixture.config.write().await;
        while config.active_widget_count() < target_count {
            let scene = scene::Scene::fullscreen(fixture.widget_uid, BTreeMap::new());
            config.scenes_mut().insert(scene.id, scene);
        }
        assert_eq!(config.active_widget_count(), target_count);
    }

    fn observe_registration_from_config_edit(fixture: &PreviewLifecycleFixture) {
        let config = Arc::clone(&fixture.config);
        let secret_store = Arc::clone(&fixture.service.secret_store);
        fixture.compositor.observe_next_registration(move || {
            assert!(
                config.try_read().is_err(),
                "registration must be enqueued before releasing the config write lock"
            );
            assert!(
                secret_store.try_write().is_err(),
                "registration must retain the account snapshot through enqueue"
            );
        });
    }

    async fn fixture_widget_id(fixture: &PreviewLifecycleFixture) -> scene::WidgetId {
        *fixture
            .config
            .read()
            .await
            .scenes()
            .get(&fixture.scene_id)
            .expect("BUG: fixture scene")
            .widgets
            .first()
            .expect("BUG: fixture widget")
            .0
    }

    fn update_widget_request(
        fixture: &PreviewLifecycleFixture,
        widget_id: scene::WidgetId,
    ) -> web::UpdateWidgetRequest {
        web::UpdateWidgetRequest {
            scene_id: fixture.scene_id.to_string(),
            id: widget_id.to_string(),
            position: web::WidgetPosition::default().into(),
            size: web::WidgetSize::Medium.into(),
            params: fields_one("label", string_value("old")).into(),
            credential_bindings: web::CredentialBindings::default().into(),
        }
    }

    fn hot_update_request(
        fixture: &PreviewLifecycleFixture,
        widget_id: scene::WidgetId,
        label: &str,
        binding: Option<&AccountId>,
    ) -> web::UpdateWidgetRequest {
        web::UpdateWidgetRequest {
            scene_id: fixture.scene_id.to_string(),
            id: widget_id.to_string(),
            position: web::WidgetPosition::default().into(),
            size: web::WidgetSize::Small.into(),
            params: fields_one("label", string_value(label)).into(),
            credential_bindings: web::CredentialBindings {
                bindings: binding
                    .map(|account| {
                        [("pool".to_owned(), account.to_string())]
                            .into_iter()
                            .collect()
                    })
                    .unwrap_or_default(),
            }
            .into(),
        }
    }

    async fn start_fixture_widget(fixture: &PreviewLifecycleFixture) -> scene::WidgetId {
        fixture
            .coordinator
            .spawn_configured_scene_widgets(&fixture.config, fixture.scene_id)
            .await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        fixture_widget_id(fixture).await
    }

    async fn start_preview(fixture: &PreviewLifecycleFixture) -> ServiceStream<Empty> {
        preview_scene(&fixture.service, &fixture.scene_id.to_string())
            .await
            .expect("BUG: preview must start")
            .body
    }

    fn scene_enabled(fixture: &PreviewLifecycleFixture, enabled: bool) -> web::UpdateSceneRequest {
        web::UpdateSceneRequest {
            id: fixture.scene_id.to_string(),
            enabled,
            cycle_duration_sec: None,
        }
    }

    async fn set_fixture_scene_enabled(fixture: &PreviewLifecycleFixture, enabled: bool) {
        update_scene(&fixture.service, scene_enabled(fixture, enabled))
            .await
            .expect("BUG: scene update must succeed");
    }

    async fn wait_for_preview_lock(service: &SceneManagementService) {
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while service.preview_scene_id.try_lock().is_ok() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the first lifecycle operation did not acquire the preview lock"
            );
            tokio::task::yield_now().await;
        }
    }

    async fn wait_for_preview_clear(service: &SceneManagementService) {
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        loop {
            if service.preview_scene_id.lock().await.is_none() {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "preview teardown did not clear the active scene"
            );
            tokio::task::yield_now().await;
        }
    }

    async fn wait_for_managed_widgets(coordinator: &Coordinator, expected: usize) {
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        loop {
            if coordinator.running_widget_count().await == expected {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "widget manager did not reach the expected running state"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn wait_for_credential_attempts(compositor: &RecordingCompositor, expected: usize) {
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while compositor.credential_update_attempt_count() < expected {
            assert!(
                tokio::time::Instant::now() < deadline,
                "credential listener did not attempt the expected updates"
            );
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn binding_only_update_targets_once_and_equivalent_binding_is_a_noop() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = start_fixture_widget(&fixture).await;
        let baseline_calls = fixture.compositor.widget_calls().len();

        update_widget(
            &fixture.service,
            hot_update_request(&fixture, widget_id, "old", Some(&fixture.account_id)),
        )
        .await
        .expect("binding update must succeed");

        fixture.compositor.wait_for_credential_push_count(1).await;

        {
            let pushes = fixture.compositor.credential_pushes();
            assert_eq!(pushes.len(), 1);
            assert_eq!(pushes[0].instance_id, widget_id.to_string());
            assert!(pushes[0].changed, "the new binding must change credentials");
        }
        assert!(
            fixture
                .compositor
                .parameter_pushes
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned")
                .is_empty()
        );
        assert!(
            !fixture.compositor.widget_calls()[baseline_calls..]
                .iter()
                .any(|call| call.starts_with("deactivate ")
                    || call.starts_with("register_retained "))
        );

        update_widget(
            &fixture.service,
            hot_update_request(&fixture, widget_id, "old", Some(&fixture.account_id)),
        )
        .await
        .expect("equivalent update must succeed");
        fixture
            .service
            .secret_store
            .write()
            .await
            .save()
            .await
            .expect("BUG: listener barrier save must succeed");
        fixture.compositor.wait_for_credential_push_count(2).await;
        assert!(
            !fixture.compositor.credential_pushes()[1].changed,
            "an equivalent binding must not change credentials"
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn binding_update_holds_config_while_waiting_for_secrets() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = fixture_widget_id(&fixture).await;
        let secret_guard = fixture.service.secret_store.write().await;
        let service = Arc::clone(&fixture.service);
        let request = hot_update_request(&fixture, widget_id, "old", Some(&fixture.account_id));
        let update = tokio::spawn(async move { update_widget(&service, request).await });
        tokio::time::timeout(ASYNC_TEST_TIMEOUT, async {
            loop {
                if fixture.config.try_read().is_err() {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("binding update must acquire config before waiting for secrets");

        assert!(
            tokio::time::timeout(Duration::from_millis(20), fixture.config.read())
                .await
                .is_err(),
            "a competing config reader must serialize behind binding update"
        );
        drop(secret_guard);
        update
            .await
            .expect("BUG: binding update task must not panic")
            .expect("BUG: binding update must converge after secrets are released");
        let _config_guard = tokio::time::timeout(ASYNC_TEST_TIMEOUT, fixture.config.read())
            .await
            .expect("config lock must be released after binding update");
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn credential_listener_drops_source_locks_before_waiting_for_receipt() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = start_fixture_widget(&fixture).await;
        fixture.compositor.hold_credential_receipts();
        let service = Arc::clone(&fixture.service);
        let request = hot_update_request(&fixture, widget_id, "old", Some(&fixture.account_id));
        let update = tokio::spawn(async move { update_widget(&service, request).await });
        fixture.compositor.wait_for_credential_push_count(1).await;

        update
            .await
            .expect("BUG: update task")
            .expect("saved binding must not await credential delivery");
        assert!(
            fixture.config.try_write().is_ok(),
            "receipt wait must release configuration"
        );
        assert!(
            fixture.service.secret_store.try_write().is_ok(),
            "receipt wait must release accounts"
        );
        fixture.compositor.release_credential_receipts();
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn dropped_credential_receipt_does_not_block_later_refreshes() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = start_fixture_widget(&fixture).await;
        fixture.compositor.hold_credential_receipts();
        let service = Arc::clone(&fixture.service);
        let request = hot_update_request(&fixture, widget_id, "old", Some(&fixture.account_id));
        let update = tokio::spawn(async move { update_widget(&service, request).await });
        fixture.compositor.wait_for_credential_push_count(1).await;

        fixture.compositor.drop_credential_receipts();
        update
            .await
            .expect("BUG: update task")
            .expect("saved binding must not await credential delivery");
        fixture
            .service
            .secret_store
            .write()
            .await
            .save()
            .await
            .expect("BUG: listener barrier save must succeed");
        fixture.compositor.wait_for_credential_push_count(2).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn retained_inactive_widget_accepts_params_and_credentials_while_detached() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = start_fixture_widget(&fixture).await;
        set_fixture_scene_enabled(&fixture, false).await;
        wait_for_managed_widgets(&fixture.coordinator, 0).await;

        update_widget(
            &fixture.service,
            hot_update_request(&fixture, widget_id, "new", Some(&fixture.account_id)),
        )
        .await
        .expect("detached retained update must succeed");
        fixture.compositor.wait_for_credential_push_count(2).await;

        let key = WidgetInstanceKey::new(widget_id.as_uuid());
        assert_eq!(
            fixture.compositor.retained_mode(key),
            Some(crate::compositor::WidgetConnectionMode::Inactive)
        );
        assert_eq!(
            fixture
                .compositor
                .retained_params(key)
                .expect("retained params")["label"],
            serde_json::json!("new")
        );
        assert!(
            fixture.compositor.retained_credentials(key).is_some(),
            "detached record must retain resolved credentials"
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_widget_to_disabled_scene_registers_it_inactive() {
        let fixture = preview_lifecycle_fixture(false, false).await;
        observe_registration_from_config_edit(&fixture);

        let widget_id = add_widget(&fixture.service, add_widget_request(&fixture))
            .await
            .expect("disabled widget add must succeed")
            .body
            .value;
        let key = WidgetInstanceKey::new(
            Uuid::parse_str(&widget_id).expect("BUG: widget response must contain a UUID"),
        );

        assert_eq!(
            fixture.compositor.retained_mode(key),
            Some(crate::compositor::WidgetConnectionMode::Inactive)
        );
        assert_eq!(fixture.coordinator.running_widget_count().await, 0);
        let calls = fixture.compositor.widget_calls();
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with("register_retained ")),
            "disabled addition must create a retained registration"
        );
        assert!(
            calls.iter().all(|call| !call.starts_with("activate ")),
            "disabled addition must not activate its retained registration"
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_widget_to_disabled_scene_at_capacity_succeeds() {
        let fixture = preview_lifecycle_fixture(false, false).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;

        add_widget(&fixture.service, add_widget_request(&fixture))
            .await
            .expect("adding an inactive widget at running capacity must succeed");

        let config = fixture.config.read().await;
        assert_eq!(config.active_widget_count(), MAX_RUNNING_WIDGETS);
        assert_eq!(
            config
                .scenes()
                .get(&fixture.scene_id)
                .expect("BUG: fixture scene")
                .widgets
                .len(),
            1
        );
        drop(config);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_widget_to_enabled_scene_at_capacity_is_rejected_without_mutation() {
        let fixture = preview_lifecycle_fixture(true, false).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;

        let status = add_widget(&fixture.service, add_widget_request(&fixture))
            .await
            .expect_err("BUG: widget above running capacity must be rejected");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        let config = fixture.config.read().await;
        assert!(
            config
                .scenes()
                .get(&fixture.scene_id)
                .expect("BUG: fixture scene")
                .widgets
                .is_empty(),
            "rejected widget must not be persisted"
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn unsupported_combined_scene_is_reported_before_running_capacity() {
        let mut fixture = preview_lifecycle_fixture(true, false).await;
        Arc::get_mut(&mut fixture.service)
            .expect("BUG: fixture owns the only service reference")
            .capabilities = bmc100_caps(None);
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;
        let mut request = add_widget_request(&fixture);
        request.size = web::WidgetSize::Full.into();

        let status = add_widget(&fixture.service, request)
            .await
            .expect_err("BUG: unsupported combined scene must be rejected");

        assert_eq!(status.code, ErrorCode::FailedPrecondition);
        assert_eq!(
            status.message.as_deref(),
            Some("This device does not support combined scenes.")
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_widget_that_reaches_running_capacity_succeeds() {
        let fixture = preview_lifecycle_fixture(true, false).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;

        add_widget(&fixture.service, add_widget_request(&fixture))
            .await
            .expect("adding the final widget within capacity must succeed");

        assert_eq!(
            fixture.config.read().await.active_widget_count(),
            MAX_RUNNING_WIDGETS
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn enabling_scene_that_reaches_running_capacity_succeeds() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        {
            let mut config = fixture.config.write().await;
            let scene = config
                .scenes_mut()
                .get_mut(&fixture.scene_id)
                .expect("BUG: fixture scene");
            let mut second_widget = scene
                .widgets
                .values()
                .next()
                .expect("BUG: fixture widget")
                .clone_with_new_id();
            second_widget.position.col = 1;
            scene.widgets.insert(second_widget.id, second_widget);
        }
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 2).await;

        update_scene(&fixture.service, scene_enabled(&fixture, true))
            .await
            .expect("enabling a multi-widget scene within capacity must succeed");

        assert_eq!(
            fixture.config.read().await.active_widget_count(),
            MAX_RUNNING_WIDGETS
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn enabling_previewed_scene_at_capacity_succeeds() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;
        let stream = start_preview(&fixture).await;

        update_scene(&fixture.service, scene_enabled(&fixture, true))
            .await
            .expect("enabling an admitted preview must not count its widgets twice");

        assert_eq!(
            fixture.config.read().await.active_widget_count(),
            MAX_RUNNING_WIDGETS
        );
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn enabling_another_scene_while_preview_fills_capacity_is_rejected() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let target_scene_id = {
            let mut target = scene::Scene::fullscreen(fixture.widget_uid, BTreeMap::new());
            target.enabled = false;
            let id = target.id;
            fixture.config.write().await.scenes_mut().insert(id, target);
            id
        };
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;
        let stream = start_preview(&fixture).await;

        let status = update_scene(
            &fixture.service,
            web::UpdateSceneRequest {
                id: target_scene_id.to_string(),
                enabled: true,
                cycle_duration_sec: None,
            },
        )
        .await
        .expect_err("BUG: preview must consume capacity when enabling another scene");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert!(
            !fixture
                .config
                .read()
                .await
                .scenes()
                .get(&target_scene_id)
                .expect("BUG: target scene")
                .enabled
        );
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn enabling_scene_at_capacity_is_rejected_while_disabling_above_capacity_succeeds() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;

        let enable = scene_enabled(&fixture, true);
        let status = update_scene(&fixture.service, enable.clone())
            .await
            .expect_err("BUG: enabling above running capacity must be rejected");
        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        {
            let config = fixture.config.read().await;
            assert!(
                !config
                    .scenes()
                    .get(&fixture.scene_id)
                    .expect("BUG: fixture scene")
                    .enabled
            );
            assert_eq!(config.active_widget_count(), MAX_RUNNING_WIDGETS);
        }

        fixture
            .config
            .write()
            .await
            .scenes_mut()
            .get_mut(&fixture.scene_id)
            .expect("BUG: fixture scene")
            .enabled = true;
        update_scene(
            &fixture.service,
            web::UpdateSceneRequest {
                enabled: false,
                ..enable
            },
        )
        .await
        .expect("disabling above running capacity must remain available");

        assert!(
            !fixture
                .config
                .read()
                .await
                .scenes()
                .get(&fixture.scene_id)
                .expect("BUG: fixture scene")
                .enabled
        );

        fixture
            .config
            .write()
            .await
            .scenes_mut()
            .get_mut(&fixture.scene_id)
            .expect("BUG: fixture scene")
            .enabled = true;
        assert_eq!(
            fixture.config.read().await.active_widget_count(),
            MAX_RUNNING_WIDGETS + 1
        );
        remove_scene(&fixture.service, &fixture.scene_id.to_string())
            .await
            .expect("removing above running capacity must remain available");
        assert!(
            !fixture
                .config
                .read()
                .await
                .scenes()
                .contains_key(&fixture.scene_id)
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test(start_paused = true)]
    async fn removing_a_previewed_scene_waits_for_its_client_to_leave() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let stream = start_preview(&fixture).await;
        let started = time::Instant::now();

        let service = fixture.service.clone();
        let scene_id = fixture.scene_id.to_string();
        let removal = tokio::spawn(async move {
            remove_scene(&service, &scene_id)
                .await
                .map(|_| ())
                .map_err(|status| status.code)
        });
        time::sleep(Duration::from_millis(100)).await;
        drop(stream);

        removal
            .await
            .expect("BUG: the removal task must not panic")
            .expect("removal must succeed once the preview has ended");
        assert!(
            started.elapsed() < PREVIEW_RELEASE_WAIT,
            "the end of the preview must end the wait, not its limit",
        );
        assert!(
            !fixture
                .config
                .read()
                .await
                .scenes()
                .contains_key(&fixture.scene_id)
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test(start_paused = true)]
    async fn removing_a_scene_still_previewed_is_refused_after_the_wait() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let stream = start_preview(&fixture).await;
        let started = time::Instant::now();

        let status = remove_scene(&fixture.service, &fixture.scene_id.to_string())
            .await
            .expect_err("a live preview must keep its scene");

        assert_eq!(status.code, ErrorCode::FailedPrecondition);
        assert!(
            started.elapsed() >= PREVIEW_RELEASE_WAIT,
            "a client that just left must get the whole wait to be seen leaving",
        );
        assert!(
            fixture
                .config
                .read()
                .await
                .scenes()
                .contains_key(&fixture.scene_id)
        );
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test(start_paused = true)]
    async fn removing_another_scene_does_not_wait_for_the_preview() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let stream = start_preview(&fixture).await;
        let started = time::Instant::now();

        let status = remove_scene(&fixture.service, &Uuid::new_v4().to_string())
            .await
            .expect_err("BUG: an unknown scene cannot be removed");

        assert_eq!(status.code, ErrorCode::NotFound);
        assert!(
            started.elapsed() < PREVIEW_RELEASE_WAIT,
            "only a preview of the removed scene is worth waiting for",
        );
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn cloning_enabled_scene_at_capacity_is_rejected() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;
        let scene_count = fixture.config.read().await.scenes().len();

        let status = clone_scene(&fixture.service, &fixture.scene_id.to_string())
            .await
            .expect_err("BUG: clone above running capacity must be rejected");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert_eq!(fixture.config.read().await.scenes().len(), scene_count);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn cloning_enabled_scene_while_preview_fills_capacity_is_rejected() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;
        let source_scene_id = fixture
            .config
            .read()
            .await
            .scenes()
            .values()
            .find(|scene| scene.enabled)
            .expect("BUG: active source scene")
            .id;
        let scene_count = fixture.config.read().await.scenes().len();
        let stream = start_preview(&fixture).await;

        let status = clone_scene(&fixture.service, &source_scene_id.to_string())
            .await
            .expect_err("BUG: preview must consume capacity when cloning an enabled scene");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert_eq!(fixture.config.read().await.scenes().len(), scene_count);
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_fullscreen_scene_at_capacity_is_rejected_without_mutation() {
        let fixture = preview_lifecycle_fixture(false, false).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;
        let scene_count = fixture.config.read().await.scenes().len();

        let status = add_fullscreen_scene(&fixture.service, add_fullscreen_scene_request(&fixture))
            .await
            .expect_err("BUG: fullscreen scene above running capacity must be rejected");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert_eq!(fixture.config.read().await.scenes().len(), scene_count);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_fullscreen_scene_while_preview_fills_capacity_is_rejected() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;
        let scene_count = fixture.config.read().await.scenes().len();
        let stream = start_preview(&fixture).await;

        let status = add_fullscreen_scene(&fixture.service, add_fullscreen_scene_request(&fixture))
            .await
            .expect_err("BUG: preview must consume capacity when adding a fullscreen scene");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert_eq!(fixture.config.read().await.scenes().len(), scene_count);
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn previewing_disabled_scene_at_running_capacity_is_rejected() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS).await;

        let Err(status) = preview_scene(&fixture.service, &fixture.scene_id.to_string()).await
        else {
            panic!("BUG: preview above running capacity must be rejected");
        };

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert!(fixture.service.preview_scene_id.lock().await.is_none());
        assert_eq!(
            fixture.config.read().await.active_widget_count(),
            MAX_RUNNING_WIDGETS
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn previewing_disabled_scene_that_reaches_capacity_succeeds() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;

        let stream = start_preview(&fixture).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;

        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn concurrent_preview_is_a_failed_precondition_not_a_capacity_error() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let stream = start_preview(&fixture).await;

        let Err(status) = preview_scene(&fixture.service, &fixture.scene_id.to_string()).await
        else {
            panic!("BUG: a second preview must be rejected");
        };

        assert_eq!(status.code, ErrorCode::FailedPrecondition);
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn adding_widget_to_disabled_preview_at_capacity_is_rejected_without_mutation() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fill_active_widgets(&fixture, MAX_RUNNING_WIDGETS - 1).await;
        let stream = start_preview(&fixture).await;
        let mut request = add_widget_request(&fixture);
        request.position.get_or_insert_default().col = 1;

        let status = add_widget(&fixture.service, request)
            .await
            .expect_err("BUG: preview widget above running capacity must be rejected");

        assert_eq!(status.code, ErrorCode::ResourceExhausted);
        assert_eq!(
            fixture
                .config
                .read()
                .await
                .scenes()
                .get(&fixture.scene_id)
                .expect("BUG: fixture scene")
                .widgets
                .len(),
            1,
            "rejected preview widget must not be persisted"
        );

        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn scene_responses_include_preview_widgets_in_running_capacity() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let expected_running_widgets = fixture.config.read().await.active_widget_count() + 1;
        let stream = start_preview(&fixture).await;
        let response = get_scenes(&fixture.service)
            .await
            .expect("BUG: get scenes must succeed")
            .body;

        assert_eq!(
            response.running_widget_count,
            u32::try_from(expected_running_widgets).expect("BUG: test count fits in u32")
        );
        assert_eq!(
            response.max_running_widget_count,
            u32::try_from(MAX_RUNNING_WIDGETS).expect("BUG: test limit fits in u32")
        );

        let response = get_scene(&fixture.service, &fixture.scene_id.to_string())
            .await
            .expect("BUG: get scene must succeed")
            .body;
        assert_eq!(
            response.running_widget_count,
            u32::try_from(expected_running_widgets).expect("BUG: test count fits in u32")
        );
        assert_eq!(
            response.max_running_widget_count,
            u32::try_from(MAX_RUNNING_WIDGETS).expect("BUG: test limit fits in u32")
        );
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn cloning_disabled_scene_registers_cloned_widgets_inactive() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        observe_registration_from_config_edit(&fixture);

        let cloned_scene_id = clone_scene(&fixture.service, &fixture.scene_id.to_string())
            .await
            .expect("disabled scene clone must succeed")
            .body
            .value;
        let cloned_scene_id = scene::SceneId::from(
            Uuid::parse_str(&cloned_scene_id).expect("BUG: clone response must contain a UUID"),
        );
        let cloned_widget_id = fixture.config.read().await.scenes()[&cloned_scene_id].widgets[0].id;
        let key = WidgetInstanceKey::new(cloned_widget_id.as_uuid());

        assert_eq!(
            fixture.compositor.retained_mode(key),
            Some(crate::compositor::WidgetConnectionMode::Inactive)
        );
        assert_eq!(fixture.coordinator.running_widget_count().await, 0);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn disabled_geometry_update_refreshes_inactive_registration() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let widget_id = fixture_widget_id(&fixture).await;
        fixture
            .coordinator
            .spawn_configured_scene_widgets(&fixture.config, fixture.scene_id)
            .await;
        observe_registration_from_config_edit(&fixture);

        update_widget(&fixture.service, update_widget_request(&fixture, widget_id))
            .await
            .expect("disabled geometry update must succeed");

        let key = WidgetInstanceKey::new(widget_id.as_uuid());
        let size = fixture
            .compositor
            .retained_size(key)
            .expect("disabled widget must retain its configured size");
        assert_eq!(
            size,
            crate::compositor::Size {
                width: 638,
                height: 238,
            }
        );
        assert_eq!(
            fixture.compositor.retained_mode(key),
            Some(crate::compositor::WidgetConnectionMode::Inactive)
        );
        assert_eq!(fixture.coordinator.running_widget_count().await, 0);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn mixed_update_applies_params_while_credential_delivery_recovers() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = start_fixture_widget(&fixture).await;
        fixture.compositor.fail_next_credential_update();

        update_widget(
            &fixture.service,
            hot_update_request(&fixture, widget_id, "new", Some(&fixture.account_id)),
        )
        .await
        .expect("saved update must not await credential delivery");
        wait_for_credential_attempts(&fixture.compositor, 1).await;
        fixture
            .service
            .secret_store
            .write()
            .await
            .save()
            .await
            .expect("BUG: credential retry wake must save");
        fixture.compositor.wait_for_credential_push_count(1).await;

        assert_eq!(
            fixture
                .compositor
                .retained_params(WidgetInstanceKey::new(widget_id.as_uuid()))
                .expect("retained params")["label"],
            serde_json::json!("new")
        );
        assert_eq!(
            fixture
                .compositor
                .parameter_pushes
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned")
                .len(),
            1
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn mixed_update_attempts_credentials_after_parameter_send_failure() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        let widget_id = start_fixture_widget(&fixture).await;
        fixture.compositor.fail_next_parameter_update();

        let status = update_widget(
            &fixture.service,
            hot_update_request(&fixture, widget_id, "new", Some(&fixture.account_id)),
        )
        .await
        .expect_err("parameter send failure must reach the caller");

        assert_eq!(status.code, ErrorCode::Internal);
        assert_eq!(fixture.compositor.credential_pushes().len(), 1);
        assert!(
            fixture
                .compositor
                .parameter_pushes
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned")
                .is_empty()
        );
        fixture.coordinator.shutdown_widget_manager().await;
    }

    async fn add_during_preview_start(preview_first: bool) {
        let fixture = preview_lifecycle_fixture(false, false).await;
        let config_guard = fixture.config.write().await;
        let stream = if preview_first {
            let service = Arc::clone(&fixture.service);
            let scene_id = fixture.scene_id;
            let preview = tokio::spawn(async move {
                preview_scene(&service, &scene_id.to_string())
                    .await
                    .expect("BUG: preview must start")
                    .body
            });
            wait_for_preview_lock(&fixture.service).await;
            let request = add_widget_request(&fixture);
            let service = Arc::clone(&fixture.service);
            let add = tokio::spawn(async move {
                add_widget(&service, request)
                    .await
                    .expect("BUG: widget add must succeed")
            });
            drop(config_guard);
            let stream = preview.await.expect("BUG: preview task");
            add.await.expect("BUG: add task");
            stream
        } else {
            let request = add_widget_request(&fixture);
            let service = Arc::clone(&fixture.service);
            let add = tokio::spawn(async move {
                add_widget(&service, request)
                    .await
                    .expect("BUG: widget add must succeed")
            });
            tokio::task::yield_now().await;
            let service = Arc::clone(&fixture.service);
            let scene_id = fixture.scene_id;
            let preview = tokio::spawn(async move {
                preview_scene(&service, &scene_id.to_string())
                    .await
                    .expect("BUG: preview must start")
                    .body
            });
            wait_for_preview_lock(&fixture.service).await;
            drop(config_guard);
            add.await.expect("BUG: add task");
            preview.await.expect("BUG: preview task")
        };
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        assert_eq!(fixture.coordinator.running_widget_count().await, 1);
        let calls = fixture.compositor.widget_calls();
        assert!(calls.iter().any(|call| call.starts_with("activate ")));
        assert!(!calls.iter().any(|call| {
            call.starts_with("deactivate ") || call.starts_with("unregister_retained ")
        }));
        drop(stream);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn add_widget_and_preview_start_converge_in_both_task_orders() {
        add_during_preview_start(true).await;
        add_during_preview_start(false).await;
    }

    async fn update_during_preview_start(preview_first: bool) {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let widget_id = fixture_widget_id(&fixture).await;
        let config_guard = fixture.config.write().await;
        let stream = if preview_first {
            let service = Arc::clone(&fixture.service);
            let scene_id = fixture.scene_id;
            let preview = tokio::spawn(async move {
                preview_scene(&service, &scene_id.to_string())
                    .await
                    .expect("BUG: preview must start")
                    .body
            });
            wait_for_preview_lock(&fixture.service).await;
            let service = Arc::clone(&fixture.service);
            let request = update_widget_request(&fixture, widget_id);
            let update = tokio::spawn(async move {
                update_widget(&service, request)
                    .await
                    .expect("BUG: widget update must succeed")
            });
            drop(config_guard);
            let stream = preview.await.expect("BUG: preview task");
            update.await.expect("BUG: update task");
            stream
        } else {
            let service = Arc::clone(&fixture.service);
            let request = update_widget_request(&fixture, widget_id);
            let update = tokio::spawn(async move {
                update_widget(&service, request)
                    .await
                    .expect("BUG: widget update must succeed")
            });
            wait_for_preview_lock(&fixture.service).await;
            let service = Arc::clone(&fixture.service);
            let scene_id = fixture.scene_id;
            let preview = tokio::spawn(async move {
                preview_scene(&service, &scene_id.to_string())
                    .await
                    .expect("BUG: preview must start")
                    .body
            });
            drop(config_guard);
            update.await.expect("BUG: update task");
            preview.await.expect("BUG: preview task")
        };

        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let retained_size = fixture
            .compositor
            .retained_size(WidgetInstanceKey::new(widget_id.as_uuid()))
            .expect("updated widget must remain registered");
        assert_eq!(
            retained_size,
            crate::compositor::Size {
                width: 638,
                height: 238
            }
        );
        drop(stream);
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn restart_update_and_preview_start_converge_in_both_lock_orders() {
        update_during_preview_start(true).await;
        update_during_preview_start(false).await;
    }

    #[tokio::test]
    async fn preview_pin_reads_layout_after_widget_start_receipts() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fixture.compositor.hold_widget_receipts();
        let service = Arc::clone(&fixture.service);
        let scene_id = fixture.scene_id;
        let preview = tokio::spawn(async move {
            preview_scene(&service, &scene_id.to_string())
                .await
                .expect("BUG: preview must start")
                .body
        });
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while !fixture
            .compositor
            .widget_calls()
            .iter()
            .any(|call| call.starts_with("activate "))
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "preview start did not enqueue widget activation"
            );
            tokio::task::yield_now().await;
        }

        {
            let mut config = tokio::time::timeout(ASYNC_TEST_TIMEOUT, fixture.config.write())
                .await
                .expect("receipt wait must release the configuration lock");
            let widget = config
                .scenes_mut()
                .get_mut(&fixture.scene_id)
                .expect("BUG: fixture scene")
                .widgets
                .first_mut()
                .expect("BUG: fixture widget")
                .1;
            widget.placement = scene::WidgetPlacement::SlotSpan(scene::SlotSpan {
                columns: 2,
                rows: 1,
            });
        }
        fixture.compositor.release_widget_receipts();
        let stream = preview.await.expect("BUG: preview task");

        {
            let lists = fixture
                .compositor
                .scene_cycling_lists
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned");
            let pinned = lists.last().expect("preview must pin a scene");
            assert_eq!(pinned.len(), 1, "preview must pin exactly one scene");
            assert_eq!(
                pinned[0].widgets[0].size,
                crate::compositor::Size {
                    width: 638,
                    height: 238,
                },
                "preview pin must include layout changes made during widget startup"
            );
        }
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn cancelled_preview_start_releases_slot() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        fixture.compositor.hold_widget_receipts();
        let service = Arc::clone(&fixture.service);
        let scene_id = fixture.scene_id;
        let preview =
            tokio::spawn(async move { preview_scene(&service, &scene_id.to_string()).await });
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while !fixture
            .compositor
            .widget_calls()
            .iter()
            .any(|call| call.starts_with("activate "))
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "preview start did not enqueue widget activation"
            );
            tokio::task::yield_now().await;
        }

        preview.abort();
        let Err(error) = preview.await else {
            panic!("BUG: preview task must report cancellation");
        };
        assert!(error.is_cancelled(), "preview task must be cancelled");
        fixture.compositor.release_widget_receipts();
        wait_for_preview_clear(&fixture.service).await;

        let stream = start_preview(&fixture).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn preview_teardown_orders_reopen_after_restoration() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let stream = start_preview(&fixture).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        fixture.compositor.hold_widget_receipts();
        drop(stream);

        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while !fixture
            .compositor
            .widget_calls()
            .iter()
            .any(|call| call.starts_with("deactivate "))
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "preview teardown did not enqueue widget deactivation"
            );
            tokio::task::yield_now().await;
        }
        tokio::task::yield_now().await;

        assert!(
            fixture.service.preview_scene_id.try_lock().is_err(),
            "preview teardown must reserve the slot until restoration is enqueued"
        );
        let service = Arc::clone(&fixture.service);
        let scene_id = fixture.scene_id;
        let reopen = tokio::spawn(async move {
            preview_scene(&service, &scene_id.to_string())
                .await
                .expect("BUG: preview must reopen")
                .body
        });
        tokio::task::yield_now().await;
        assert!(!reopen.is_finished(), "preview reopened before restoration");
        fixture.compositor.release_widget_receipts();
        let reopened_stream = reopen.await.expect("BUG: preview reopen task");
        {
            let lists = fixture
                .compositor
                .scene_cycling_lists
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned");
            assert_eq!(
                lists.last().map(Vec::len),
                Some(1),
                "reopened preview pin must follow the old cycling restoration"
            );
        }
        drop(reopened_stream);
        wait_for_preview_clear(&fixture.service).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn update_survives_enabled_scene_handoff_to_preview() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        fixture
            .coordinator
            .spawn_configured_scene_widgets(&fixture.config, fixture.scene_id)
            .await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let stream = start_preview(&fixture).await;
        let widget_id = fixture_widget_id(&fixture).await;

        fixture.compositor.hold_widget_receipts();
        let service = Arc::clone(&fixture.service);
        let request = update_widget_request(&fixture, widget_id);
        let update = tokio::spawn(async move {
            update_widget(&service, request)
                .await
                .expect("BUG: widget update must succeed")
        });
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while !fixture
            .compositor
            .widget_calls()
            .iter()
            .any(|call| call.starts_with("deactivate "))
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "replacement did not enqueue its cutoff"
            );
            tokio::task::yield_now().await;
        }

        set_fixture_scene_enabled(&fixture, false).await;
        fixture.compositor.release_widget_receipts();
        update.await.expect("BUG: update task");
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let retained_size = fixture
            .compositor
            .retained_size(WidgetInstanceKey::new(widget_id.as_uuid()))
            .expect("updated widget must remain registered");
        assert_eq!(
            retained_size,
            crate::compositor::Size {
                width: 638,
                height: 238
            }
        );

        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        wait_for_managed_widgets(&fixture.coordinator, 0).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn cancelled_replacement_update_still_starts_the_saved_successor() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        fixture
            .coordinator
            .spawn_configured_scene_widgets(&fixture.config, fixture.scene_id)
            .await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let widget_id = fixture_widget_id(&fixture).await;

        fixture.compositor.hold_widget_receipts();
        let service = Arc::clone(&fixture.service);
        let request = update_widget_request(&fixture, widget_id);
        let request_task = tokio::spawn(async move { update_widget(&service, request).await });
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        while !fixture
            .compositor
            .widget_calls()
            .iter()
            .any(|call| call.starts_with("deactivate "))
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "saved replacement did not enqueue its cutoff"
            );
            tokio::task::yield_now().await;
        }

        request_task.abort();
        fixture.compositor.release_widget_receipts();
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let key = WidgetInstanceKey::new(widget_id.as_uuid());
        let deadline = tokio::time::Instant::now() + ASYNC_TEST_TIMEOUT;
        loop {
            let retained_size = fixture.compositor.retained_size(key);
            if retained_size
                == Some(crate::compositor::Size {
                    width: 638,
                    height: 238,
                })
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "detached update did not register the saved successor"
            );
            tokio::task::yield_now().await;
        }
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn enabling_during_preview_keeps_widget_running_after_stream_drop() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let stream = start_preview(&fixture).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;

        set_fixture_scene_enabled(&fixture, true).await;
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;

        set_fixture_scene_enabled(&fixture, false).await;
        wait_for_managed_widgets(&fixture.coordinator, 0).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn enabling_during_preview_recovers_a_missing_widget() {
        let fixture = preview_lifecycle_fixture(false, true).await;
        let stream = start_preview(&fixture).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let widget_id = fixture_widget_id(&fixture).await;
        fixture
            .coordinator
            .enqueue_widget_replacement(WidgetInstanceKey::new(widget_id.as_uuid()))
            .await
            .wait()
            .await;
        wait_for_managed_widgets(&fixture.coordinator, 0).await;

        set_fixture_scene_enabled(&fixture, true).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;

        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        set_fixture_scene_enabled(&fixture, false).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }

    #[tokio::test]
    async fn disabling_during_preview_defers_stop_until_stream_drop() {
        let fixture = preview_lifecycle_fixture(true, true).await;
        fixture
            .coordinator
            .spawn_configured_scene_widgets(&fixture.config, fixture.scene_id)
            .await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        let stream = start_preview(&fixture).await;

        set_fixture_scene_enabled(&fixture, false).await;
        wait_for_managed_widgets(&fixture.coordinator, 1).await;
        drop(stream);
        wait_for_preview_clear(&fixture.service).await;
        wait_for_managed_widgets(&fixture.coordinator, 0).await;
        fixture.coordinator.shutdown_widget_manager().await;
    }
}
