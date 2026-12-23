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

//! A recording [`Compositor`] double, shared by the tests in this crate.

use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bmc_platform::{HardwareProfile, Product};

use super::*;

pub(crate) const ASYNC_TEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(crate) struct CredentialPush {
    pub(crate) instance_id: InstanceId,
    pub(crate) changed: bool,
}
pub(crate) type ParameterPush = (InstanceId, serde_json::Map<String, serde_json::Value>);
type RetainedCredentials = (
    serde_json::Map<String, serde_json::Value>,
    CredentialSecrets,
);
type HeldCredentialReceipt = (tokio::sync::oneshot::Sender<bool>, bool);
type RegistrationObserver = Box<dyn FnOnce() + Send>;

/// What the display was told about alarms, in the order it was told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AlarmMessage {
    List(Vec<AlarmListItem>),
    Result {
        ticket: AlarmTicket,
        outcome: AlarmOutcome,
        id: Option<String>,
    },
    DraftRing {
        ticket: AlarmTicket,
        ring_utc: Option<u32>,
    },
}

/// What the display was told about scenes, in the order it was told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SceneMessage {
    Installed(Vec<InstalledWidgetItem>, usize),
    List(Vec<SceneListItem>),
    Result {
        ticket: SceneTicket,
        outcome: SceneOutcome,
        scene_id: Option<String>,
    },
}

#[derive(Default)]
pub(crate) struct RecordingCompositor {
    hardware_capabilities: Option<HardwareCapabilities>,
    pub(crate) scene_cycling_configs: Mutex<Vec<SceneCycling>>,
    pub(crate) scene_cycling_lists: Mutex<Vec<Vec<SceneLayout>>>,
    pub(crate) parameter_pushes: Mutex<Vec<ParameterPush>>,
    pub(crate) connected: Mutex<BTreeSet<InstanceId>>,
    credential_pushes: Mutex<Vec<CredentialPush>>,
    widget_calls: Mutex<Vec<String>>,
    settings: Mutex<Vec<SettingUpdate>>,
    retained_modes: Mutex<BTreeMap<WidgetInstanceKey, WidgetConnectionMode>>,
    retained_sizes: Mutex<BTreeMap<WidgetInstanceKey, Size>>,
    retained_params: Mutex<BTreeMap<WidgetInstanceKey, serde_json::Map<String, serde_json::Value>>>,
    retained_files: Mutex<BTreeMap<WidgetInstanceKey, BTreeMap<String, std::path::PathBuf>>>,
    registered_params:
        Mutex<BTreeMap<WidgetInstanceKey, Vec<serde_json::Map<String, serde_json::Value>>>>,
    retained_credentials: Mutex<BTreeMap<WidgetInstanceKey, RetainedCredentials>>,
    held_widget_receipts: Mutex<Option<Vec<tokio::sync::oneshot::Sender<()>>>>,
    held_credential_receipts: Mutex<Option<Vec<HeldCredentialReceipt>>>,
    next_registration_observer: Mutex<Option<RegistrationObserver>>,
    next_credential_error: Mutex<Option<CompositorError>>,
    next_parameter_error: Mutex<Option<CompositorError>>,
    credential_update_attempts: AtomicUsize,
    shutdown_calls: AtomicUsize,
    report_ip_broadcasts: AtomicUsize,
    finish_setup_failed_broadcasts: AtomicUsize,
    pub(crate) wifi_scans: Mutex<Vec<WifiScanAnswer>>,
    pub(crate) wifi_join_answers: Mutex<Vec<(WifiJoinId, WifiJoinAnswer)>>,
    pub(crate) wifi_setup_clients: Mutex<Vec<bool>>,
    pub(crate) access_points: Mutex<Vec<Option<AccessPointInfo>>>,
    alarm_messages: Mutex<Vec<AlarmMessage>>,
    alarm_management: Mutex<Option<tokio::sync::mpsc::UnboundedSender<AlarmManagementCommand>>>,
    scene_messages: Mutex<Vec<SceneMessage>>,
    scene_management: Mutex<Option<tokio::sync::mpsc::UnboundedSender<SceneManagementCommand>>>,
}

impl RecordingCompositor {
    pub(crate) fn alarm_messages(&self) -> Vec<AlarmMessage> {
        self.alarm_messages
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone()
    }

    /// Ask about alarms as an overlay does, once their receiver was taken.
    pub(crate) fn request_alarm_management(&self, command: AlarmManagementCommand) {
        self.alarm_management
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .as_ref()
            .expect("BUG: nobody has taken the alarm management receiver")
            .send(command)
            .expect("BUG: the alarm management receiver must be alive");
    }

    pub(crate) fn scene_messages(&self) -> Vec<SceneMessage> {
        self.scene_messages
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone()
    }

    /// Ask about scenes as an overlay does, once their receiver was taken.
    pub(crate) fn request_scene_management(&self, command: SceneManagementCommand) {
        self.scene_management
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .as_ref()
            .expect("BUG: nobody has taken the scene management receiver")
            .send(command)
            .expect("BUG: the scene management receiver must be alive");
    }

    fn record_scene_message(&self, message: SceneMessage) {
        self.scene_messages
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(message);
    }

    fn record_alarm_message(&self, broadcast: AlarmMessage) {
        self.alarm_messages
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(broadcast);
    }

    pub(crate) fn with_hardware_capabilities(hardware_capabilities: HardwareCapabilities) -> Self {
        Self {
            hardware_capabilities: Some(hardware_capabilities),
            ..Self::default()
        }
    }

    fn record(&self, call: String) {
        self.widget_calls
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(call);
    }

    pub(crate) fn widget_calls(&self) -> Vec<String> {
        self.widget_calls
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone()
    }

    pub(crate) async fn wait_for_setting(&self, expected: &SettingUpdate) {
        tokio::time::timeout(ASYNC_TEST_TIMEOUT, async {
            while !self
                .settings
                .lock()
                .expect("BUG: recording compositor lock must not be poisoned")
                .contains(expected)
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{expected:?} was never broadcast"));
    }

    pub(crate) fn shutdown_call_count(&self) -> usize {
        self.shutdown_calls.load(Ordering::Relaxed)
    }

    pub(crate) fn report_ip_broadcast_count(&self) -> usize {
        self.report_ip_broadcasts.load(Ordering::Relaxed)
    }

    pub(crate) fn finish_setup_failed_broadcast_count(&self) -> usize {
        self.finish_setup_failed_broadcasts.load(Ordering::Relaxed)
    }

    pub(crate) fn credential_update_attempt_count(&self) -> usize {
        self.credential_update_attempts.load(Ordering::Relaxed)
    }

    pub(crate) fn credential_pushes(&self) -> Vec<CredentialPush> {
        self.credential_pushes
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone()
    }

    pub(crate) fn clear_credential_pushes(&self) {
        self.credential_pushes
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clear();
    }

    pub(crate) async fn wait_for_credential_push_count(&self, expected: usize) {
        tokio::time::timeout(ASYNC_TEST_TIMEOUT, async {
            loop {
                let actual = self
                    .credential_pushes
                    .lock()
                    .expect("BUG: recording compositor lock must not be poisoned")
                    .len();
                assert!(
                    actual <= expected,
                    "credential push count exceeded {expected}: {actual}"
                );
                if actual == expected {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("credential refreshes must be enqueued");
    }

    pub(crate) fn retained_mode(&self, key: WidgetInstanceKey) -> Option<WidgetConnectionMode> {
        self.retained_modes
            .lock()
            .expect("BUG: retained-mode lock must not be poisoned")
            .get(&key)
            .copied()
    }

    pub(crate) fn retained_params(
        &self,
        key: WidgetInstanceKey,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.retained_params
            .lock()
            .expect("BUG: retained-params lock must not be poisoned")
            .get(&key)
            .cloned()
    }

    pub(crate) fn retained_files(
        &self,
        key: WidgetInstanceKey,
    ) -> Option<BTreeMap<String, std::path::PathBuf>> {
        self.retained_files
            .lock()
            .expect("BUG: retained-files lock must not be poisoned")
            .get(&key)
            .cloned()
    }

    /// The params every registration of `key` carried, in order;
    /// unlike `retained_params`, a later params update does not touch it.
    pub(crate) fn registered_params(
        &self,
        key: WidgetInstanceKey,
    ) -> Vec<serde_json::Map<String, serde_json::Value>> {
        self.registered_params
            .lock()
            .expect("BUG: registered-params lock must not be poisoned")
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn retained_size(&self, key: WidgetInstanceKey) -> Option<Size> {
        self.retained_sizes
            .lock()
            .expect("BUG: retained-size lock must not be poisoned")
            .get(&key)
            .copied()
    }

    pub(crate) fn retained_credentials(
        &self,
        key: WidgetInstanceKey,
    ) -> Option<RetainedCredentials> {
        self.retained_credentials
            .lock()
            .expect("BUG: retained-credentials lock must not be poisoned")
            .get(&key)
            .cloned()
    }

    pub(crate) fn hold_widget_receipts(&self) {
        *self
            .held_widget_receipts
            .lock()
            .expect("BUG: receipt gate lock must not be poisoned") = Some(Vec::new());
    }

    pub(crate) fn observe_next_registration(&self, observer: impl FnOnce() + Send + 'static) {
        *self
            .next_registration_observer
            .lock()
            .expect("BUG: registration observer lock must not be poisoned") =
            Some(Box::new(observer));
    }

    pub(crate) fn release_widget_receipts(&self) {
        let receipts = self
            .held_widget_receipts
            .lock()
            .expect("BUG: receipt gate lock must not be poisoned")
            .take()
            .expect("BUG: widget receipts were not held");
        for receipt in receipts {
            let _ = receipt.send(());
        }
    }

    pub(crate) fn hold_credential_receipts(&self) {
        *self
            .held_credential_receipts
            .lock()
            .expect("BUG: credential receipt gate lock must not be poisoned") = Some(Vec::new());
    }

    pub(crate) fn release_credential_receipts(&self) {
        let receipts = self
            .held_credential_receipts
            .lock()
            .expect("BUG: credential receipt gate lock must not be poisoned")
            .take()
            .expect("BUG: credential receipts were not held");
        for (receipt, changed) in receipts {
            let _ = receipt.send(changed);
        }
    }

    pub(crate) fn drop_credential_receipts(&self) {
        self.held_credential_receipts
            .lock()
            .expect("BUG: credential receipt gate lock must not be poisoned")
            .take()
            .expect("BUG: credential receipts were not held");
    }

    pub(crate) fn fail_next_credential_update(&self) {
        *self
            .next_credential_error
            .lock()
            .expect("BUG: credential failure lock must not be poisoned") = Some(
            CompositorError::SendError("injected credential update failure".to_owned()),
        );
    }

    pub(crate) fn fail_next_parameter_update(&self) {
        *self
            .next_parameter_error
            .lock()
            .expect("BUG: parameter failure lock must not be poisoned") = Some(
            CompositorError::SendError("injected parameter update failure".to_owned()),
        );
    }

    fn widget_receipt(&self, operation: &'static str) -> CompositorReceipt {
        let mut held = self
            .held_widget_receipts
            .lock()
            .expect("BUG: receipt gate lock must not be poisoned");
        let Some(receipts) = held.as_mut() else {
            return CompositorReceipt::completed(operation);
        };
        let (applied, receipt) = CompositorReceipt::pending(operation);
        receipts.push(applied);
        receipt
    }

    fn credential_receipt(&self, changed: bool) -> CredentialUpdateReceipt {
        let mut held = self
            .held_credential_receipts
            .lock()
            .expect("BUG: credential receipt gate lock must not be poisoned");
        let Some(receipts) = held.as_mut() else {
            return CredentialUpdateReceipt::completed(changed);
        };
        let (applied, receipt) = CredentialUpdateReceipt::pending();
        receipts.push((applied, changed));
        receipt
    }
}

impl Compositor for RecordingCompositor {
    fn start(&self) -> Result<String, CompositorError> {
        Ok("test-display".to_owned())
    }

    fn hardware_capabilities(&self) -> HardwareCapabilities {
        self.hardware_capabilities
            .unwrap_or_else(|| HardwareProfile::for_product(Product::Bmc100).capabilities())
    }

    fn enqueue_register_widget(
        &self,
        registration: WidgetRegistration,
    ) -> Result<CompositorReceipt, CompositorError> {
        if let Some(observer) = self
            .next_registration_observer
            .lock()
            .expect("BUG: registration observer lock must not be poisoned")
            .take()
        {
            observer();
        }
        self.retained_sizes
            .lock()
            .expect("BUG: retained-size lock must not be poisoned")
            .insert(
                registration.key,
                Size {
                    width: registration.initial_config.width,
                    height: registration.initial_config.height,
                },
            );
        self.retained_params
            .lock()
            .expect("BUG: retained-params lock must not be poisoned")
            .insert(registration.key, registration.initial_config.params.clone());
        self.retained_files
            .lock()
            .expect("BUG: retained-files lock must not be poisoned")
            .insert(registration.key, registration.initial_config.files.clone());
        self.retained_credentials
            .lock()
            .expect("BUG: retained-credentials lock must not be poisoned")
            .insert(
                registration.key,
                (
                    registration.initial_config.credentials.clone(),
                    registration.initial_config.credential_secrets.clone(),
                ),
            );
        self.retained_modes
            .lock()
            .expect("BUG: retained-mode lock must not be poisoned")
            .entry(registration.key)
            .or_insert(registration.connection_mode);
        self.registered_params
            .lock()
            .expect("BUG: registered-params lock must not be poisoned")
            .entry(registration.key)
            .or_default()
            .push(registration.initial_config.params.clone());
        self.record(format!("register_retained {}", registration.key));
        Ok(self.widget_receipt("register widget"))
    }

    fn enqueue_activate_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<CompositorReceipt, CompositorError> {
        let mut modes = self
            .retained_modes
            .lock()
            .expect("BUG: retained-mode lock must not be poisoned");
        let Some(mode) = modes.get_mut(&key) else {
            return Ok(CompositorReceipt::not_applied("activate widget"));
        };
        *mode = WidgetConnectionMode::Accepting;
        self.record(format!("activate {key}"));
        Ok(self.widget_receipt("activate widget"))
    }

    fn enqueue_deactivate_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<CompositorReceipt, CompositorError> {
        if let Some(mode) = self
            .retained_modes
            .lock()
            .expect("BUG: retained-mode lock must not be poisoned")
            .get_mut(&key)
        {
            *mode = WidgetConnectionMode::Inactive;
        }
        self.record(format!("deactivate {key}"));
        Ok(self.widget_receipt("deactivate widget"))
    }

    fn enqueue_unregister_widget(
        &self,
        key: WidgetInstanceKey,
    ) -> Result<CompositorReceipt, CompositorError> {
        self.retained_modes
            .lock()
            .expect("BUG: retained-mode lock must not be poisoned")
            .remove(&key);
        self.retained_params
            .lock()
            .expect("BUG: retained-params lock must not be poisoned")
            .remove(&key);
        self.retained_files
            .lock()
            .expect("BUG: retained-files lock must not be poisoned")
            .remove(&key);
        self.retained_sizes
            .lock()
            .expect("BUG: retained-size lock must not be poisoned")
            .remove(&key);
        self.retained_credentials
            .lock()
            .expect("BUG: retained-credentials lock must not be poisoned")
            .remove(&key);
        self.record(format!("unregister_retained {key}"));
        Ok(self.widget_receipt("unregister widget"))
    }

    fn set_active_scene(&self, _layout: SceneLayout) -> Result<(), CompositorError> {
        Ok(())
    }

    fn set_scene_cycling(&self, scenes: Vec<SceneLayout>) -> Result<(), CompositorError> {
        self.scene_cycling_lists
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(scenes);
        Ok(())
    }

    fn set_scene_cycling_config(&self, config: SceneCycling) -> Result<(), CompositorError> {
        self.scene_cycling_configs
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(config);
        Ok(())
    }

    fn set_scene_cycling_suspended(&self, _suspended: bool) -> Result<(), CompositorError> {
        Ok(())
    }

    fn reset_to_first_scene(&self) -> Result<(), CompositorError> {
        Ok(())
    }

    fn broadcast_setting(&self, setting: SettingUpdate) -> Result<(), CompositorError> {
        self.settings
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(setting);
        Ok(())
    }

    fn broadcast_wifi_scan(&self, answer: WifiScanAnswer) -> Result<(), CompositorError> {
        self.wifi_scans
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(answer);
        Ok(())
    }

    fn answer_wifi_join(
        &self,
        join: WifiJoinId,
        answer: WifiJoinAnswer,
    ) -> Result<(), CompositorError> {
        self.wifi_join_answers
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push((join, answer));
        Ok(())
    }

    fn broadcast_wifi_setup_client(&self, joined: bool) -> Result<(), CompositorError> {
        self.wifi_setup_clients
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(joined);
        Ok(())
    }

    fn broadcast_access_point(&self, ap: Option<AccessPointInfo>) -> Result<(), CompositorError> {
        self.access_points
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(ap);
        Ok(())
    }

    fn update_widget_params(
        &self,
        key: WidgetInstanceKey,
        params: serde_json::Map<String, serde_json::Value>,
        files: BTreeMap<String, std::path::PathBuf>,
    ) -> Result<(), CompositorError> {
        if let Some(error) = self
            .next_parameter_error
            .lock()
            .expect("BUG: parameter failure lock must not be poisoned")
            .take()
        {
            return Err(error);
        }
        if let Some(stored) = self
            .retained_params
            .lock()
            .expect("BUG: retained-params lock must not be poisoned")
            .get_mut(&key)
        {
            *stored = params.clone();
        }
        if let Some(stored) = self
            .retained_files
            .lock()
            .expect("BUG: retained-files lock must not be poisoned")
            .get_mut(&key)
        {
            *stored = files;
        }
        self.parameter_pushes
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push((key.to_string(), params));
        Ok(())
    }

    fn enqueue_update_widget_credentials(
        &self,
        key: WidgetInstanceKey,
        credentials: serde_json::Map<String, serde_json::Value>,
        secrets: CredentialSecrets,
    ) -> Result<CredentialUpdateReceipt, CompositorError> {
        self.credential_update_attempts
            .fetch_add(1, Ordering::Relaxed);
        if let Some(error) = self
            .next_credential_error
            .lock()
            .expect("BUG: credential failure lock must not be poisoned")
            .take()
        {
            return Err(error);
        }
        self.record(format!("credentials {key}"));
        let changed = {
            let mut retained = self
                .retained_credentials
                .lock()
                .expect("BUG: retained-credentials lock must not be poisoned");
            retained
                .get_mut(&key)
                .is_some_and(|(stored_credentials, stored_secrets)| {
                    let changed = *stored_credentials != credentials || *stored_secrets != secrets;
                    *stored_credentials = credentials.clone();
                    *stored_secrets = secrets.clone();
                    changed
                })
        };
        self.credential_pushes
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .push(CredentialPush {
                instance_id: key.to_string(),
                changed,
            });
        Ok(self.credential_receipt(changed))
    }

    fn action_receiver(&self) -> tokio::sync::mpsc::UnboundedReceiver<WidgetAction> {
        let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        rx
    }

    fn settings_receiver(&self) -> tokio::sync::mpsc::UnboundedReceiver<SettingsCommand> {
        let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        rx
    }

    fn alarm_receiver(&self) -> tokio::sync::mpsc::UnboundedReceiver<AlarmCommand> {
        let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        rx
    }

    fn alarm_management_receiver(
        &self,
    ) -> tokio::sync::mpsc::UnboundedReceiver<AlarmManagementCommand> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        *self
            .alarm_management
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned") = Some(tx);
        rx
    }

    fn scene_management_receiver(
        &self,
    ) -> tokio::sync::mpsc::UnboundedReceiver<SceneManagementCommand> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        *self
            .scene_management
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned") = Some(tx);
        rx
    }

    fn wifi_setup_receiver(&self) -> tokio::sync::mpsc::UnboundedReceiver<WifiSetupCommand> {
        let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        rx
    }

    fn device_info_receiver(&self) -> tokio::sync::mpsc::UnboundedReceiver<DeviceInfoCommand> {
        let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        rx
    }

    fn request_status_sender(&self) -> tokio::sync::mpsc::UnboundedSender<LedRequestStatusEvent> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        tx
    }

    fn subscribe_events(&self) -> tokio::sync::broadcast::Receiver<CompositorEvent> {
        let (_tx, rx) = tokio::sync::broadcast::channel(16);
        rx
    }

    fn active_scene_watch(&self) -> tokio::sync::watch::Receiver<Option<ActiveScene>> {
        let (_tx, rx) = tokio::sync::watch::channel(None);
        rx
    }

    fn connected_widgets_watch(&self) -> tokio::sync::watch::Receiver<BTreeSet<InstanceId>> {
        let connected = self
            .connected
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone();
        let (_tx, rx) = tokio::sync::watch::channel(connected);
        rx
    }

    fn shutdown(&self) -> Result<(), CompositorError> {
        self.shutdown_calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn broadcast_report_ip(&self) -> Result<(), CompositorError> {
        self.report_ip_broadcasts.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn broadcast_finish_setup_failed(&self) -> Result<(), CompositorError> {
        self.finish_setup_failed_broadcasts
            .fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn broadcast_scenes(&self, scenes: Vec<SceneListItem>) -> Result<(), CompositorError> {
        self.record_scene_message(SceneMessage::List(scenes));
        Ok(())
    }

    fn broadcast_installed_widgets(
        &self,
        widgets: Vec<InstalledWidgetItem>,
        widget_room: usize,
    ) -> Result<(), CompositorError> {
        self.record_scene_message(SceneMessage::Installed(widgets, widget_room));
        Ok(())
    }

    fn answer_scene_request(
        &self,
        ticket: SceneTicket,
        outcome: SceneOutcome,
        scene_id: Option<String>,
    ) -> Result<(), CompositorError> {
        self.record_scene_message(SceneMessage::Result {
            ticket,
            outcome,
            scene_id,
        });
        Ok(())
    }

    fn broadcast_alarms(&self, alarms: Vec<AlarmListItem>) -> Result<(), CompositorError> {
        self.record_alarm_message(AlarmMessage::List(alarms));
        Ok(())
    }

    fn answer_alarm_edit(
        &self,
        ticket: AlarmTicket,
        outcome: AlarmOutcome,
        id: Option<String>,
    ) -> Result<(), CompositorError> {
        self.record_alarm_message(AlarmMessage::Result {
            ticket,
            outcome,
            id,
        });
        Ok(())
    }

    fn answer_draft_ring(
        &self,
        ticket: AlarmTicket,
        ring_utc: Option<u32>,
    ) -> Result<(), CompositorError> {
        self.record_alarm_message(AlarmMessage::DraftRing { ticket, ring_utc });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BTreeMap, Compositor, CredentialSecrets, RecordingCompositor, WidgetConnectionMode,
        WidgetInitialConfig, WidgetInstanceKey, WidgetRegistration,
    };

    fn registration(key: WidgetInstanceKey) -> WidgetRegistration {
        WidgetRegistration {
            key,
            connection_mode: WidgetConnectionMode::Inactive,
            initial_config: WidgetInitialConfig {
                width: 1280,
                height: 480,
                viewport_shape: bmc_widget_protocol::ViewportShape::Rectangular,
                display: bmc_widget_protocol::DisplayInfo::BMC100,
                params: serde_json::Map::new(),
                credentials: serde_json::Map::new(),
                credential_secrets: CredentialSecrets::default(),
                files: BTreeMap::new(),
                token: key.to_string(),
            },
        }
    }

    #[test]
    fn shutdown_calls_are_counted() {
        let compositor = RecordingCompositor::default();

        compositor.shutdown().expect("BUG: recording shutdown");
        compositor.shutdown().expect("BUG: recording shutdown");

        assert_eq!(compositor.shutdown_call_count(), 2);
    }

    #[test]
    fn reregistration_preserves_connection_mode() {
        let compositor = RecordingCompositor::default();
        let key = WidgetInstanceKey::new(uuid::Uuid::new_v4());

        compositor
            .enqueue_register_widget(registration(key))
            .expect("BUG: initial registration");
        compositor
            .enqueue_activate_widget(key)
            .expect("BUG: activate registration");
        compositor
            .enqueue_register_widget(registration(key))
            .expect("BUG: refresh active registration");
        assert_eq!(
            compositor.retained_mode(key),
            Some(WidgetConnectionMode::Accepting)
        );

        compositor
            .enqueue_deactivate_widget(key)
            .expect("BUG: deactivate registration");
        compositor
            .enqueue_register_widget(registration(key))
            .expect("BUG: refresh inactive registration");
        assert_eq!(
            compositor.retained_mode(key),
            Some(WidgetConnectionMode::Inactive)
        );
    }
}
