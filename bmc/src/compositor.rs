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

//! Compositor trait abstraction for widget rendering.
//!
//! The compositor runs in a separate thread (using calloop) while the main application runs
//! on tokio. Communication happens via channels.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use bmc_net_types::wifi::EncryptionType;
use bmc_shared_time::time::WeekDay;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, watch};

use crate::manager::BmcState;

pub use crate::data::{SceneCycling, SceneCyclingTransition};
pub use crate::scene::WidgetSize;
pub use bmc_platform::{DisplayInfo, DisplayShape, HardwareCapabilities, SlotGrid};
pub use bmc_upgrade_types::{DownloadProgress, ExecutionId, UpgradeKind};
pub use bmc_widget_protocol::{
    ActionPayload, CredentialSecrets, LedRequestId, LedRequestStatus, SettingUpdate,
    WidgetInitialConfig, WidgetInstanceKey,
};

#[cfg(test)]
pub(crate) mod testing;

pub type InstanceId = String;

impl From<crate::scene::WidgetId> for WidgetInstanceKey {
    fn from(value: crate::scene::WidgetId) -> Self {
        Self::new(value.as_uuid())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetPlacement {
    pub instance_id: InstanceId,
    pub position: Position,
    pub size: Size,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetConnectionMode {
    Accepting,
    Inactive,
}

#[derive(Debug, Clone)]
pub struct WidgetRegistration {
    pub key: WidgetInstanceKey,
    pub connection_mode: WidgetConnectionMode,
    pub initial_config: WidgetInitialConfig,
}

#[derive(Debug)]
pub struct CompositorReceipt {
    operation: &'static str,
    applied: tokio::sync::oneshot::Receiver<()>,
}

#[derive(Debug)]
pub struct CredentialUpdateReceipt {
    changed: tokio::sync::oneshot::Receiver<bool>,
}

impl CredentialUpdateReceipt {
    #[must_use]
    pub fn pending() -> (tokio::sync::oneshot::Sender<bool>, Self) {
        let (changed_tx, changed) = tokio::sync::oneshot::channel();
        (changed_tx, Self { changed })
    }

    #[must_use]
    pub fn completed(changed: bool) -> Self {
        let (changed_tx, receipt) = Self::pending();
        let _ = changed_tx.send(changed);
        receipt
    }

    pub async fn wait(self) -> Result<bool, CompositorError> {
        match tokio::time::timeout(WIDGET_COMMAND_ACK_TIMEOUT, self.changed).await {
            Ok(Ok(changed)) => Ok(changed),
            Ok(Err(_)) => Err(CompositorError::ReceiptDropped("update widget credentials")),
            Err(_) => Err(CompositorError::ReceiptTimeout("update widget credentials")),
        }
    }
}

impl CompositorReceipt {
    #[must_use]
    pub fn pending(operation: &'static str) -> (tokio::sync::oneshot::Sender<()>, Self) {
        let (applied_tx, applied) = tokio::sync::oneshot::channel();
        (applied_tx, Self { operation, applied })
    }

    #[must_use]
    pub fn completed(operation: &'static str) -> Self {
        let (applied_tx, receipt) = Self::pending(operation);
        let _ = applied_tx.send(());
        receipt
    }

    #[must_use]
    pub fn not_applied(operation: &'static str) -> Self {
        let (_, receipt) = Self::pending(operation);
        receipt
    }

    pub async fn wait(self) -> Result<(), CompositorError> {
        match tokio::time::timeout(WIDGET_COMMAND_ACK_TIMEOUT, self.applied).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(CompositorError::ReceiptDropped(self.operation)),
            Err(_) => Err(CompositorError::ReceiptTimeout(self.operation)),
        }
    }
}

pub const WIDGET_COMMAND_ACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneLayout {
    /// Identifies which scene this layout came from; the compositor matches
    /// it against its cycling list to update entries in place instead of
    /// rebuilding. `None` marks the no-scene sentinel — the layout the
    /// tracker falls back to with nothing configured — which
    /// [`SceneLayout::placeholder`] resolves to [`ScenePlaceholder::Empty`].
    pub scene_id: Option<crate::scene::SceneId>,
    /// Per-scene automatic cycling duration override. `None` uses the
    /// global scene-cycling default.
    pub cycle_duration: Option<std::time::Duration>,
    /// Combined scenes are drawn with a separator grid between grid cells;
    /// fullscreen scenes are not. See the renderer's grid drawing.
    pub combined: bool,
    pub widgets: Vec<WidgetPlacement>,
}

/// What a scene shows while none of its widgets has rendered content yet.
/// Derived by [`SceneLayout::placeholder`]; the renderer consults it only
/// for scenes without a committed widget buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenePlaceholder {
    /// Combined scene with no widgets configured: there is nothing to load,
    /// so it shows the separator grid with empty cells instead of the logo.
    Grid,
    /// The no-scene sentinel (`scene_id == None`): the product's branding
    /// without the "Loading scene…" caption,
    /// which would suggest a load that is not happening.
    Empty,
    /// A configured scene whose widgets have not painted their first frame:
    /// the product's branding with the "Loading scene…" caption.
    Loading,
}

impl SceneLayout {
    /// The placeholder to show while this scene has no rendered widget.
    #[must_use]
    pub fn placeholder(&self) -> ScenePlaceholder {
        if self.combined && self.widgets.is_empty() {
            ScenePlaceholder::Grid
        } else if self.scene_id.is_some() {
            ScenePlaceholder::Loading
        } else {
            ScenePlaceholder::Empty
        }
    }
}

/// Why the BMC application declined a restart the settings tray asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclineReason {
    UpgradeInProgress,
    RestartFailed,
}

/// Names the request an answer about alarms belongs to.
/// The compositor hands one out with each request and finds the overlay that asked by it,
/// so bmc only passes it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AlarmTicket(pub u64);

/// An alarm being set on the display and not saved yet, in the protocol's numbers: bmc validates them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlarmDraft {
    pub hour: u32,
    pub minute: u32,
    /// Monday in bit 0 through Sunday in bit 6; none rings once.
    pub days_mask: u32,
}

/// An alarm change an overlay asked for, in the protocol's numbers: bmc validates them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlarmEdit {
    Add(AlarmDraft),
    Reschedule { id: String, draft: AlarmDraft },
    SetEnabled { id: String, enabled: bool },
    Remove { id: String },
}

impl AlarmEdit {
    /// The alarm it changes; `None` for one not made yet.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Add(_) => None,
            Self::Reschedule { id, .. } | Self::SetEnabled { id, .. } | Self::Remove { id } => {
                Some(id)
            }
        }
    }
}

/// How an alarm change an overlay asked for ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlarmOutcome {
    Ok,
    NotFound,
    /// The request could not be carried out, for a reason the protocol does not name.
    Failed,
    /// The device could not store the change.
    NotSaved,
    /// The device could not set the alarm to ring, or take it off.
    NotScheduled,
}

/// One alarm as an overlay lists it, in the protocol's numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmListItem {
    pub id: String,
    pub hour: u32,
    pub minute: u32,
    /// Monday in bit 0 through Sunday in bit 6; none rings once.
    pub days_mask: u32,
    pub enabled: bool,
    /// `None` while the alarm is off, or while bmc has no ring worked out for it.
    pub next_ring: Option<AlarmNextRing>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlarmNextRing {
    pub utc_seconds: u32,
    /// The weekday on the device's clock then.
    pub weekday: WeekDay,
    pub kind: RingKind,
}

/// What an alarm's next ring is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingKind {
    /// The alarm's own time.
    Scheduled,
    /// A pending snooze.
    Snoozed,
}

#[derive(Debug, Clone)]
pub struct WidgetAction {
    pub instance_id: InstanceId,
    pub payload: ActionPayload,
}

/// LED request status flowing back to the originating widget: bmc
/// emits, the compositor relays as a `led_request_status` event.
#[derive(Debug, Clone)]
pub struct LedRequestStatusEvent {
    pub instance_id: InstanceId,
    pub request_id: LedRequestId,
    pub status: LedRequestStatus,
}

/// Latest active-scene snapshot, delivered over a `watch` channel so a
/// consumer always sees current truth instead of a lossy event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveScene {
    pub scene_id: crate::scene::SceneId,
    pub widget_ids: Vec<InstanceId>,
}

/// Process-local identity for one upgrade display run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UpgradeGeneration(usize);

impl UpgradeGeneration {
    #[must_use]
    pub const fn new(value: usize) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Current stage of a system upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpgradePhase {
    FirmwareDownloading,
    FirmwareVerifying,
    FirmwareApplying,
    PackageRealizing,
    PackageVerifying,
    PackageBuilding,
    PackageActivating,
}

/// Current upgrade view projected from the internal run stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradeRunStatus {
    Running {
        kind: UpgradeKind,
        phase: Option<UpgradePhase>,
        progress: Option<DownloadProgress>,
    },
    /// The upgrade handed the device over to its reboot.
    Rebooting {
        kind: UpgradeKind,
    },
    Succeeded {
        kind: UpgradeKind,
    },
    Failed {
        kind: UpgradeKind,
        reason: String,
    },
}

/// Latest coherent status of one upgrade generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeRunSnapshot {
    pub generation: UpgradeGeneration,
    /// The offer this run was started from; `None` for a run that has none.
    pub id: Option<ExecutionId>,
    pub state: UpgradeRunStatus,
}

/// The touch sequence comes as two edges rather than a pulse per touch,
/// since libinput reports nothing for a finger at rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompositorEvent {
    /// A finger landed on an untouched panel.
    TouchSequenceStarted,
    /// The last finger left the panel.
    TouchSequenceEnded,
}

/// Lossless settings commands routed through the compositor-owned mpsc channel
/// instead of the lossy broadcast stream.
#[derive(Debug)]
pub enum SettingsCommand {
    /// Display-brightness change requested by the settings-tray overlay (0-100).
    SetBrightness(u8),
    /// Sound-volume change requested by the settings-tray overlay (0-100).
    SetVolume(u8),
    /// Night-mode toggle requested by the settings-tray overlay.
    ToggleNightMode,
    /// Device restart requested by the settings-tray overlay; bmc may decline.
    Restart,
    /// WiFi-reconfiguration entry requested by the settings-tray overlay.
    ReconfigureWifi,
    /// Device language picked on an overlay, as the BCP-47 tag it sent; bmc refuses one it does not offer.
    SetLanguage(String),
}

/// Lossless requests about alarms an overlay sends over `deck_alarm_management_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlarmManagementCommand {
    /// Answered with exactly one [`Compositor::answer_alarm_edit`] carrying `ticket`.
    Edit {
        ticket: AlarmTicket,
        edit: AlarmEdit,
    },
    /// When `draft` would ring, answered with exactly one
    /// [`Compositor::answer_draft_ring`] carrying `ticket`.
    QueryDraftRing {
        ticket: AlarmTicket,
        draft: AlarmDraft,
    },
}

/// Names the request an answer about scenes belongs to, as [`AlarmTicket`] does for alarms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SceneTicket(pub u64);

/// Requests about scenes an overlay sends over `deck_scene_management_v1`,
/// each answered by a fresh [`Compositor::broadcast_scenes`],
/// and all but `List` then by [`Compositor::answer_scene_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneManagementCommand {
    List,
    SetEnabled {
        ticket: SceneTicket,
        scene_id: String,
        enabled: bool,
    },
    Move {
        ticket: SceneTicket,
        scene_id: String,
        to_index: usize,
    },
    /// The scene `scene_id`, or a new one, holding exactly `widgets`, saved whole or not at all.
    /// An existing scene is saved only while it is at `revision`, as [`SceneListItem`] gave it.
    Save {
        ticket: SceneTicket,
        scene_id: Option<String>,
        revision: u32,
        widgets: Vec<SceneLayoutWidget>,
    },
    Delete {
        ticket: SceneTicket,
        scene_id: String,
    },
}

/// A widget of a scene an overlay saves: one the scene holds, named by `id`, or a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneLayoutWidget {
    pub id: Option<String>,
    /// As [`InstalledWidgetItem::widget_type`] names it.
    pub widget_type: String,
    pub size: WidgetSize,
    pub row: u8,
    pub col: u8,
}

impl SceneManagementCommand {
    /// The ticket its answer goes back under; `None` for a list, which has no answer of its own.
    #[must_use]
    pub fn ticket(&self) -> Option<SceneTicket> {
        match self {
            Self::List => None,
            Self::SetEnabled { ticket, .. }
            | Self::Move { ticket, .. }
            | Self::Save { ticket, .. }
            | Self::Delete { ticket, .. } => Some(*ticket),
        }
    }
}

/// How a scene request an overlay made ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneOutcome {
    Ok,
    /// No scene or widget has the id the request named.
    NotFound,
    /// A preview is open or the widget packages are reloading, so the same request may pass shortly.
    Busy,
    /// The device runs as many widgets as it can.
    CapacityFull,
    /// The scene changed since the revision the save named.
    Conflict,
    /// A widget the request names is not installed, or does not draw at the size it asks for.
    Unavailable,
    /// The request breaks the scene grid: a widget past its edge, on another, or laid out twice.
    Invalid,
    /// Not done, for a reason the protocol does not name.
    Failed,
}

/// One scene as `deck_scene_management_v1` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneListItem {
    pub id: String,
    /// Changes with the scene's widgets and their places.
    pub revision: u32,
    /// In the scene's order.
    pub widgets: Vec<SceneListWidget>,
    pub enabled: bool,
    pub current: bool,
}

/// One widget placed in a listed scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneListWidget {
    pub id: String,
    /// As [`InstalledWidgetItem::widget_type`] names it.
    pub widget_type: String,
    /// Empty for a widget whose package is not installed.
    pub name: String,
    pub size: WidgetSize,
    pub row: u8,
    pub col: u8,
}

/// An installed widget an overlay can place, with the sizes it can take on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledWidgetItem {
    pub widget_type: String,
    pub name: String,
    pub sizes: Vec<WidgetSize>,
}

/// Lossless alarm commands routed through the compositor-owned mpsc channel
/// instead of the lossy broadcast stream.
#[derive(Debug)]
pub enum AlarmCommand {
    /// Alarm dismissal requested by the alarm overlay.
    Dismiss,
    /// Alarm snooze requested by the alarm overlay.
    Snooze,
}

/// Commands the device-info overlay sends over `deck_device_info_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceInfoCommand {
    /// Leave the settings step with the saved settings.
    /// A refusal or failure is answered by [`Compositor::broadcast_finish_setup_failed`].
    FinishSetup,
}

/// Wi-Fi setup commands the device-info
/// overlay sends over `deck_wifi_setup_v1`.
#[derive(Clone, PartialEq, Eq)]
pub enum WifiSetupCommand {
    /// Answered by [`Compositor::broadcast_wifi_scan`].
    Scan,
    /// Join the scanned network `id` names.
    /// `password` is `None` for an open one.
    Connect {
        join: WifiJoinId,
        id: u32,
        password: Option<String>,
    },
    /// Join a network by name, scanned or not.
    /// `password` is `None` for an open one.
    ConnectHidden {
        join: WifiJoinId,
        ssid: String,
        encryption: EncryptionType,
        password: Option<String>,
    },
}

/// Keeps the password out of the logs a command is traced into.
impl std::fmt::Debug for WifiSetupCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted = |password: &Option<String>| password.as_ref().map(|_| "<redacted>");
        match self {
            Self::Scan => f.write_str("Scan"),
            Self::Connect { join, id, password } => f
                .debug_struct("Connect")
                .field("join", join)
                .field("id", id)
                .field("password", &redacted(password))
                .finish(),
            Self::ConnectHidden {
                join,
                ssid,
                encryption,
                password,
            } => f
                .debug_struct("ConnectHidden")
                .field("join", join)
                .field("ssid", ssid)
                .field("encryption", encryption)
                .field("password", &redacted(password))
                .finish(),
        }
    }
}

/// One entry of a Wi-Fi scan, as the device-info overlay is told it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiScanEntry {
    /// bmc's id for the entry's name and encryption,
    /// the same on every scan.
    pub id: u32,
    pub ssid: String,
    pub signal_dbm: i32,
    pub secured: bool,
}

/// How a Wi-Fi setup scan ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiScanAnswer {
    /// The networks it found, none if none are around.
    Found(Vec<WifiScanEntry>),
    /// It failed or was refused, so it says
    /// nothing of which networks are around.
    Failed,
}

/// The compositor's name for the `deck_wifi_join_v1` object that answers one join.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WifiJoinId(pub u64);

/// What one Wi-Fi setup join is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiJoinAnswer {
    Started,
    Declined(WifiConnectDecline),
}

/// Why a Wi-Fi setup join did not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiConnectDecline {
    Busy,
    UnknownNetwork,
    NotInSetup,
    MissingPassword,
    MissingName,
    /// The compositor could not hand the request to bmc.
    Unavailable,
}

/// Setup access point shown on the device-info overlay's setup-start screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessPointInfo {
    pub ssid: String,
    /// Address the setup wizard is reached at, e.g. `http://10.0.0.21/`.
    /// bmc owns the AP addressing so the overlay hard-codes nothing.
    pub setup_url: String,
}

/// Setup-flow step mirrored to the device-info overlay via `deck_device_info_v1`.
/// Mirrors `InitSetupState` with an extra `Idle` so the current value
/// is always well-defined for the on-bind replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupProgress {
    Idle,
    ConnectingToWifi {
        wifi_ssid: String,
    },
    SwitchingUplink,
    WifiConnectionSuccess,
    WifiConnectionFailed,
    WifiReconfigSuccess,
    DeviceSetupSuccess,
    /// Setup cannot continue; `restarting` says whether bmc resolves it
    /// by restarting or resetting the device.
    UnexpectedError {
        restarting: bool,
    },
}

#[derive(Debug, Error)]
pub enum CompositorError {
    #[error("compositor not started")]
    NotStarted,
    #[error("compositor already started")]
    AlreadyStarted,
    #[error("widget not found: {0}")]
    WidgetNotFound(InstanceId),
    #[error("widget already registered: {0}")]
    WidgetAlreadyRegistered(InstanceId),
    #[error("failed to send command to compositor: {0}")]
    SendError(String),
    #[error("compositor thread error: {0}")]
    ThreadError(String),
    #[error("compositor dropped the {0} receipt before applying it")]
    ReceiptDropped(&'static str),
    #[error("compositor did not apply {0} within the acknowledgement timeout")]
    ReceiptTimeout(&'static str),
}

/// Trait for compositor implementations.
///
/// The compositor is responsible for:
/// - Managing the Wayland display socket
/// - Rendering widget surfaces to the screen
/// - Handling widget lifecycle (connect, disconnect)
/// - Routing settings updates to widgets
/// - Forwarding widget action requests to the main app
///
/// Implementations run in a separate thread due to calloop's blocking nature.
/// Communication with the main tokio runtime happens via channels.
pub trait Compositor: Send + Sync {
    /// Start the compositor and return the Wayland display socket name.
    fn start(&self) -> Result<String, CompositorError>;

    /// Hardware-neutral display and feature capabilities for the active
    /// product, mapped from the hardware profile by the compositor.
    fn hardware_capabilities(&self) -> HardwareCapabilities;

    /// Whether the display offers the device's languages, settled once before it starts.
    fn offers_languages(&self) -> bool {
        false
    }

    /// Publish the latest complete upgrade presentation snapshot.
    fn set_upgrade_state(&self, _state: UpgradeRunSnapshot) -> Result<(), CompositorError> {
        Ok(())
    }

    fn clear_upgrade_state(&self) -> Result<(), CompositorError> {
        Ok(())
    }

    fn enqueue_register_widget(
        &self,
        registration: WidgetRegistration,
    ) -> Result<CompositorReceipt, CompositorError>;

    fn enqueue_activate_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<CompositorReceipt, CompositorError>;

    fn enqueue_deactivate_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<CompositorReceipt, CompositorError>;

    fn enqueue_unregister_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<CompositorReceipt, CompositorError>;

    /// Set the active scene layout (visible widgets and positions).
    fn set_active_scene(&self, layout: SceneLayout) -> Result<(), CompositorError>;

    /// Set all scene layouts for drag-based cycling between scenes.
    fn set_scene_cycling(&self, scenes: Vec<SceneLayout>) -> Result<(), CompositorError>;

    /// Set scene cycling behavior configuration.
    fn set_scene_cycling_config(&self, config: SceneCycling) -> Result<(), CompositorError>;

    /// Gate automatic scene cycling without touching the user's configured
    /// `SceneCycling.enabled`, so resuming cannot override a user who turned
    /// cycling off themselves.
    fn set_scene_cycling_suspended(&self, suspended: bool) -> Result<(), CompositorError>;

    /// Jump the cycler back to the first scene.
    fn reset_to_first_scene(&self) -> Result<(), CompositorError>;

    /// Broadcast a setting update to all connected widgets.
    fn broadcast_setting(&self, setting: SettingUpdate) -> Result<(), CompositorError>;

    /// Report the effective display brightness (0-100) to the settings-tray
    /// overlay via the `deck_settings_v1` `brightness` event. Default: no-op
    /// (only the real compositor drives an overlay).
    fn broadcast_brightness(&self, _value: u8) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the effective sound volume (0-100) to the settings-tray overlay
    /// via the `deck_settings_v1` `volume` event. Default: no-op.
    fn broadcast_volume(&self, _value: u8) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the night-mode state and when it ends, as display text in the device language,
    /// to the settings-tray overlay via the `deck_settings_v1` `night_mode` event.
    /// `until` is `None` while night mode is disabled. Default: no-op.
    fn broadcast_night_mode(
        &self,
        _active: bool,
        _until: Option<&str>,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report a declined restart request to the settings-tray overlay via the
    /// one-shot `deck_settings_v1` event. Default: no-op.
    fn broadcast_restart_declined(&self, _reason: DeclineReason) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the WiFi setup-AP SSID to the settings-tray overlay via the
    /// `deck_settings_v1` `wifi_ap` event. `None` means setup mode is inactive.
    /// Default: no-op.
    fn broadcast_wifi_ap(&self, _ssid: Option<String>) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Answer a Wi-Fi setup scan via the `deck_wifi_setup_v1` `network` events
    /// and the `scan_done` that closes them, or one `scan_failed`.
    ///
    /// Default: no-op.
    fn broadcast_wifi_scan(&self, _answer: WifiScanAnswer) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report whether a client has joined the setup access point
    /// via the `deck_wifi_setup_v1` `setup_client` event.
    ///
    /// Default: no-op.
    fn broadcast_wifi_setup_client(&self, _joined: bool) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Answer the one join `join` names, on its `deck_wifi_join_v1` object.
    ///
    /// Default: no-op.
    fn answer_wifi_join(
        &self,
        _join: WifiJoinId,
        _answer: WifiJoinAnswer,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Tell every overlay the version of the device's packages
    /// via the `deck_platform_v1` `packages_version` event; `None` on a device that cannot tell it.
    ///
    /// Default: no-op.
    fn broadcast_packages_version(&self, _version: Option<String>) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the complete alarm list
    /// via `deck_alarm_management_v1`'s `alarms_begin`, `alarm` and `alarms_done`. Default: no-op.
    fn broadcast_alarms(&self, _alarms: Vec<AlarmListItem>) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the complete scene list
    /// via `deck_scene_management_v1`'s `scenes_begin`, `scene` and `scenes_done`. Default: no-op.
    fn broadcast_scenes(&self, _scenes: Vec<SceneListItem>) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the installed widgets an overlay can place, and how many more widgets
    /// the device can run, via `deck_scene_management_v1`'s `installed_widget` events.
    /// Default: no-op.
    fn broadcast_installed_widgets(
        &self,
        _widgets: Vec<InstalledWidgetItem>,
        _widget_room: usize,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Answer the scene request `ticket` came with,
    /// via `deck_scene_management_v1`'s `scene_result`;
    /// `scene_id` is the scene a save saved. Default: no-op.
    fn answer_scene_request(
        &self,
        _ticket: SceneTicket,
        _outcome: SceneOutcome,
        _scene_id: Option<String>,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Answer the alarm change `ticket` came with,
    /// via `deck_alarm_management_v1`'s `alarm_result`; `id` is the alarm it concerned. Default: no-op.
    fn answer_alarm_edit(
        &self,
        _ticket: AlarmTicket,
        _outcome: AlarmOutcome,
        _id: Option<String>,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Tell the overlay that asked under `ticket` when its draft would ring,
    /// in Unix seconds, via `deck_alarm_management_v1`'s `draft_ring`. Default: no-op.
    fn answer_draft_ring(
        &self,
        _ticket: AlarmTicket,
        _ring_utc: Option<u32>,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the device lifecycle state to the device-info overlay
    /// via the `deck_device_info_v1` `device_state` event. Default: no-op.
    fn broadcast_device_state(&self, _state: BmcState) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report a setup-flow transition to the device-info overlay
    /// via the `deck_device_info_v1` `setup_progress` event. Default: no-op.
    fn broadcast_setup_progress(&self, _progress: SetupProgress) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Report the setup access point to the device-info overlay
    /// via the `deck_device_info_v1` `access_point` event.
    /// `None` means the AP is down. Default: no-op.
    fn broadcast_access_point(&self, _ap: Option<AccessPointInfo>) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Ask the device-info overlay to show the device address, via the
    /// one-shot `deck_device_info_v1` `report_ip` event. Default: no-op.
    fn broadcast_report_ip(&self) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Tell the device-info overlay its `finish_setup` was not carried out,
    /// via the one-shot `deck_device_info_v1` `finish_setup_failed` event. Default: no-op.
    fn broadcast_finish_setup_failed(&self) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Broadcast that the alarm is ringing to the alarm-overlay via `deck_alarm_v1`
    /// `alarm_ringing` event.
    /// Default: no-op.
    fn broadcast_alarm_ring(
        &self,
        _time: String,
        _period: String,
        _label: String,
        _snooze_allowed: bool,
    ) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Broadcast that the alarm stopped to the alarm-overlay via `deck_alarm_v1`
    /// `alarm_stopped` event.
    /// Default: no-op.
    fn broadcast_alarm_stop(&self) -> Result<(), CompositorError> {
        Ok(())
    }

    /// Push fresh params to a single running widget without stopping
    /// its process. Only valid when geometry (size) is unchanged —
    /// callers route through `unregister_widget` + `register_widget`
    /// for size changes since the widget's EGL surface and Slint scene
    /// are sized at the initial configure.
    /// `files` is the id-to-path map for the same params;
    /// implementations store it with them.
    ///
    /// Implementations must also refresh the instance's stored initial config.
    /// A crash respawn re-execs the binary without re-reading any configuration,
    /// so whatever is stored here is what the widget comes back with.
    fn update_widget_params(
        &self,
        key: WidgetInstanceKey,
        params: serde_json::Map<String, serde_json::Value>,
        files: BTreeMap<String, PathBuf>,
    ) -> Result<(), CompositorError>;

    /// Enqueue a re-resolved credential set for one retained widget.
    ///
    /// The compositor drops the push when the values match.
    /// The receipt reports whether retained state changed, so callers only
    /// accelerate a pending restart after a semantic credential edit.
    ///
    /// Refreshes the stored initial config for the same reason
    /// [`Compositor::update_widget_params`] does.
    fn enqueue_update_widget_credentials(
        &self,
        key: WidgetInstanceKey,
        credentials: serde_json::Map<String, serde_json::Value>,
        secrets: bmc_widget_protocol::CredentialSecrets,
    ) -> Result<CredentialUpdateReceipt, CompositorError>;

    /// Get a receiver for widget action requests (sound, LED).
    fn action_receiver(&self) -> mpsc::UnboundedReceiver<WidgetAction>;

    /// Get a receiver for one-shot settings commands (brightness, WiFi reconfigure).
    fn settings_receiver(&self) -> mpsc::UnboundedReceiver<SettingsCommand>;

    /// Get a receiver for one-shot alarm commands (dismiss, snooze) sent by the
    /// alarm overlay over `deck_alarm_v1`.
    fn alarm_receiver(&self) -> mpsc::UnboundedReceiver<AlarmCommand>;

    /// Get a receiver for the requests about alarms
    /// an overlay sends over `deck_alarm_management_v1`.
    fn alarm_management_receiver(&self) -> mpsc::UnboundedReceiver<AlarmManagementCommand>;

    /// Get a receiver for the requests about scenes
    /// an overlay sends over `deck_scene_management_v1`.
    fn scene_management_receiver(&self) -> mpsc::UnboundedReceiver<SceneManagementCommand>;

    /// Get a receiver for the Wi-Fi setup commands
    /// the device-info overlay sends over `deck_wifi_setup_v1`.
    fn wifi_setup_receiver(&self) -> mpsc::UnboundedReceiver<WifiSetupCommand>;

    /// Get a receiver for the commands
    /// the device-info overlay sends over `deck_device_info_v1`.
    fn device_info_receiver(&self) -> mpsc::UnboundedReceiver<DeviceInfoCommand>;

    /// Get a sender for LED request status updates flowing back to the
    /// originating widget. The compositor owns the receiver and emits
    /// `led_request_status` events on the matching widget surface.
    fn request_status_sender(&self) -> mpsc::UnboundedSender<LedRequestStatusEvent>;

    /// This stream carries screen activity only;
    /// scene and connection state use watch receivers.
    fn subscribe_events(&self) -> broadcast::Receiver<CompositorEvent>;

    /// Latest active scene as a `watch` channel; `None` means no scene is
    /// active. Latest-value delivery — a consumer never misses the current
    /// scene to a lagged stream.
    fn active_scene_watch(&self) -> watch::Receiver<Option<ActiveScene>>;

    /// Set of currently connected widget instance ids as a `watch`
    /// channel. Consumers reconcile against it (e.g. sweeping a
    /// disconnected widget's effects) instead of reacting to one-shot
    /// disconnect events that a lagged stream could drop.
    fn connected_widgets_watch(&self) -> watch::Receiver<BTreeSet<InstanceId>>;

    /// Shutdown the compositor.
    fn shutdown(&self) -> Result<(), CompositorError>;
}

/// Reset the cycler to the first scene each time the panel is blanked, so
/// the frame is already on glass when the backlight returns.
pub(crate) async fn run_screen_blank_reset_task(
    mut screen_blanked_rx: broadcast::Receiver<()>,
    compositor: Arc<dyn Compositor>,
) {
    loop {
        // `Lagged` still means the panel went dark; the reset is idempotent, so
        // fall through instead of skipping it.
        match screen_blanked_rx.recv().await {
            Ok(()) => {}
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::warn!(skipped = n, "screen_blanked receiver lagged");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
        if let Err(err) = compositor.reset_to_first_scene() {
            tracing::warn!(error = %err, "Failed to reset to the first scene on blank");
        }
    }
}

/// Hold cycling off for as long as night mode lasts, and land on the first
/// scene when it starts.
pub(crate) async fn run_night_mode_cycling_task(
    mut night_mode_active_rx: watch::Receiver<bool>,
    compositor: Arc<dyn Compositor>,
) {
    // The sender may have written before this subscribe, so force the first
    // changed() to deliver the init state.
    night_mode_active_rx.mark_changed();

    // night_mode_active_rx.changed() fires also when the value was unchanged -
    // track the changes locally.
    let mut night_mode_was_active = false;
    loop {
        if night_mode_active_rx.changed().await.is_err() {
            tracing::info!("night mode watch channel closed; startup listener exiting");
            break;
        }

        let night_mode_active = *night_mode_active_rx.borrow();

        if let Err(err) = compositor.set_scene_cycling_suspended(night_mode_active) {
            tracing::warn!(error = %err, "Failed to suspend scene cycling on night mode");
        }

        if night_mode_active
            && !night_mode_was_active
            && let Err(err) = compositor.reset_to_first_scene()
        {
            tracing::warn!(error = %err, "Failed to reset to the first scene on night mode");
        }

        night_mode_was_active = night_mode_active;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CompositorError, CompositorReceipt, CredentialUpdateReceipt, SceneLayout, ScenePlaceholder,
        WidgetPlacement, WifiJoinId, WifiSetupCommand,
    };

    #[test]
    fn a_traced_connect_command_hides_its_password() {
        let command = WifiSetupCommand::Connect {
            join: WifiJoinId(1),
            id: 7,
            password: Some("hunter22".to_owned()),
        };
        let traced = format!("{command:?}");
        assert!(!traced.contains("hunter22"), "password in {traced}");
        assert!(
            traced.contains("redacted"),
            "a set password reads as set: {traced}"
        );
    }

    #[test]
    fn a_traced_hidden_connect_command_hides_its_password() {
        let command = WifiSetupCommand::ConnectHidden {
            join: WifiJoinId(1),
            ssid: "HiddenNet".to_owned(),
            encryption: bmc_net_types::wifi::EncryptionType::Wpa2,
            password: Some("hunter22".to_owned()),
        };
        let traced = format!("{command:?}");
        assert!(!traced.contains("hunter22"), "password in {traced}");
        assert!(traced.contains("HiddenNet"), "the name stays: {traced}");
    }

    fn placement() -> WidgetPlacement {
        WidgetPlacement {
            instance_id: "widget".to_owned(),
            position: super::Position { x: 0, y: 0 },
            size: super::Size {
                width: 317,
                height: 238,
            },
            visible: true,
        }
    }

    #[test]
    fn sentinel_layout_shows_empty_placeholder() {
        assert_eq!(
            SceneLayout::default().placeholder(),
            ScenePlaceholder::Empty
        );
    }

    #[test]
    fn empty_combined_scene_shows_grid() {
        let layout = SceneLayout {
            scene_id: Some(crate::scene::SceneId::generate()),
            combined: true,
            ..SceneLayout::default()
        };
        assert_eq!(layout.placeholder(), ScenePlaceholder::Grid);
    }

    #[test]
    fn unpainted_combined_scene_with_widgets_shows_loading_placeholder() {
        let layout = SceneLayout {
            scene_id: Some(crate::scene::SceneId::generate()),
            combined: true,
            widgets: vec![placement()],
            ..SceneLayout::default()
        };
        assert_eq!(layout.placeholder(), ScenePlaceholder::Loading);
    }

    #[test]
    fn unpainted_fullscreen_scene_shows_loading_placeholder() {
        let layout = SceneLayout {
            scene_id: Some(crate::scene::SceneId::generate()),
            widgets: vec![placement()],
            ..SceneLayout::default()
        };
        assert_eq!(layout.placeholder(), ScenePlaceholder::Loading);
    }

    #[tokio::test]
    async fn dropped_receipt_is_reported_without_waiting_for_timeout() {
        let (applied, receipt) = CompositorReceipt::pending("register widget");
        drop(applied);

        assert!(matches!(
            receipt.wait().await,
            Err(CompositorError::ReceiptDropped("register widget"))
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn receipt_wait_has_the_widget_command_timeout() {
        let (_applied, receipt) = CompositorReceipt::pending("deactivate widget");

        assert!(matches!(
            receipt.wait().await,
            Err(CompositorError::ReceiptTimeout("deactivate widget"))
        ));
    }

    #[tokio::test]
    async fn credential_receipt_reports_the_retained_state_change() {
        let receipt = CredentialUpdateReceipt::completed(true);

        assert!(
            receipt
                .wait()
                .await
                .expect("BUG: completed receipt must resolve")
        );
    }

    #[tokio::test]
    async fn dropped_credential_receipt_uses_the_widget_receipt_error() {
        let (changed, receipt) = CredentialUpdateReceipt::pending();
        drop(changed);

        assert!(matches!(
            receipt.wait().await,
            Err(CompositorError::ReceiptDropped("update widget credentials"))
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn credential_receipt_uses_the_widget_command_timeout() {
        let (_changed, receipt) = CredentialUpdateReceipt::pending();

        assert!(matches!(
            receipt.wait().await,
            Err(CompositorError::ReceiptTimeout("update widget credentials"))
        ));
    }
}
