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

use bmc::compositor::{
    AccessPointInfo, AlarmListItem, AlarmOutcome, AlarmTicket, CompositorEvent, DeclineReason,
    InstalledWidgetItem, SceneCycling, SceneLayout, SceneListItem, SceneOutcome, SceneTicket,
    SetupProgress, UpgradeRunSnapshot, WidgetAction, WidgetInstanceKey, WidgetRegistration,
    WifiJoinAnswer, WifiJoinId, WifiScanAnswer,
};
use bmc::manager::BmcState;
use bmc_widget_protocol::SettingUpdate;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug)]
pub enum CompositorCommand {
    RegisterRetainedWidget {
        registration: WidgetRegistration,
        applied: tokio::sync::oneshot::Sender<()>,
    },
    ActivateWidget {
        key: WidgetInstanceKey,
        applied: tokio::sync::oneshot::Sender<()>,
    },
    DeactivateWidget {
        key: WidgetInstanceKey,
        applied: tokio::sync::oneshot::Sender<()>,
    },
    UnregisterRetainedWidget {
        key: WidgetInstanceKey,
        applied: tokio::sync::oneshot::Sender<()>,
    },
    SetActiveScene {
        layout: SceneLayout,
    },
    SetSceneCycling {
        scenes: Vec<SceneLayout>,
    },
    SetSceneCyclingConfig {
        config: SceneCycling,
    },
    /// Gate automatic cycling independently of the user's configured
    /// `enabled`.
    SetSceneCyclingSuspended {
        suspended: bool,
    },
    ResetToFirstScene,
    BroadcastSetting {
        setting: SettingUpdate,
    },
    SetBrightness {
        value: u8,
    },
    SetWifiAp {
        ssid: Option<String>,
    },
    WifiScan {
        answer: WifiScanAnswer,
    },
    SetWifiSetupClient {
        joined: bool,
    },
    AnswerWifiJoin {
        join: WifiJoinId,
        answer: WifiJoinAnswer,
    },
    SetVolume {
        value: u8,
    },
    SetNightMode {
        active: bool,
        until: Option<String>,
    },
    SetUpgradeState {
        state: UpgradeRunSnapshot,
    },
    ClearUpgradeState,
    RestartDeclined {
        reason: DeclineReason,
    },
    SetPackagesVersion {
        version: Option<String>,
    },
    SetScenes {
        scenes: Vec<SceneListItem>,
    },
    SetInstalledWidgets {
        widgets: Vec<InstalledWidgetItem>,
        widget_room: usize,
    },
    AnswerSceneRequest {
        ticket: SceneTicket,
        outcome: SceneOutcome,
        scene_id: Option<String>,
    },
    SetAlarms {
        alarms: Vec<AlarmListItem>,
    },
    AnswerAlarmEdit {
        ticket: AlarmTicket,
        outcome: AlarmOutcome,
        id: Option<String>,
    },
    AnswerDraftRing {
        ticket: AlarmTicket,
        ring_utc: Option<u32>,
    },
    /// Push fresh params to a running widget without respawning it.
    /// Only valid when geometry (size) is unchanged; the widget keeps
    /// its EGL surface and Slint scene and re-reads its manifest
    /// options from the new `params` event.
    UpdateWidgetParams {
        key: WidgetInstanceKey,
        params: serde_json::Map<String, serde_json::Value>,
        files: BTreeMap<String, PathBuf>,
    },
    /// Push a re-resolved credential set to a retained widget registration.
    UpdateWidgetCredentials {
        key: WidgetInstanceKey,
        credentials: serde_json::Map<String, serde_json::Value>,
        secrets: bmc_widget_protocol::CredentialSecrets,
        changed: tokio::sync::oneshot::Sender<bool>,
    },
    Shutdown,
    RingAlarm {
        time: String,
        period: String,
        label: String,
        snooze_allowed: bool,
    },
    StopAlarm,
    SetDeviceState {
        state: BmcState,
    },
    SetSetupProgress {
        progress: SetupProgress,
    },
    SetAccessPoint {
        ap: Option<AccessPointInfo>,
    },
    ReportIp,
    FinishSetupFailed,
}

#[derive(Debug)]
pub enum CompositorResponse {
    Started { wayland_display: String },
    Event(CompositorEvent),
    Action(WidgetAction),
    ShutdownComplete,
    Error { message: String },
}
