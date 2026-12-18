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

use crate::system_upgrade::SystemUpgradeService;
use crate::wifi_setup::SetupJoin;
use crate::{
    BmcManager,
    compositor::{Compositor, DeviceInfoCommand},
    config::ConfigHandle,
    manager::{BmcState, InitialSetupError, NetworkProtocolConfig, WifiNetworkConfig},
};
use anyhow::Context as _;
use bmc_platform::HardwareProfile;
use bmc_shared_time::time::{DateFormat, TimeSystem, Timezone};
use bmc_shared_utils::{
    number_format::NumberFormat, temperature::TemperatureUnit, unit_system::UnitSystem,
};
use bmc_upgrade::firmware::FirmwareIndex;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use thiserror::Error;
use tokio::{
    sync::{
        RwLock,
        mpsc::UnboundedReceiver,
        oneshot,
        watch::{self, Receiver},
    },
    task::JoinHandle,
};
use tracing::{error, info, warn};

const REBOOT_SLEEP_DURATION: Duration = Duration::from_secs(10);

/// How long boser gets to write the bosminer config once started,
/// enough for procd to respawn a crashed boser several times.
const BOSER_CONFIG_TIMEOUT: Duration = Duration::from_secs(60);

/// How long loopback gets to come back after the network restart:
/// the restart returns before netifd has brought the interfaces up again.
const LOOPBACK_TIMEOUT: Duration = Duration::from_secs(30);

/// How often a wait checks again: a bind or a stat is cheap,
/// and the step is small against the outages it waits out.
const READINESS_POLL: Duration = Duration::from_millis(250);

#[derive(Clone, Debug)]
pub(crate) struct StateService {
    sender: Arc<watch::Sender<Option<InitSetupState>>>,
}
impl StateService {
    pub(crate) fn new() -> Self {
        let (sender, _) = watch::channel(None);

        Self {
            sender: Arc::new(sender),
        }
    }

    fn notify(&self, value: InitSetupState) {
        let value = Some(value);

        self.sender.send_if_modified(|current| {
            if *current != value {
                *current = value;
                return true;
            }
            false
        });
    }

    pub(crate) fn subscribe(&self) -> Receiver<Option<InitSetupState>> {
        self.sender.subscribe()
    }
}

#[derive(Debug)]
pub(crate) struct InitialSetup<T: BmcManager, F: FirmwareIndex> {
    manager: Arc<T>,
    in_progress: Arc<AtomicBool>,
    state_service: StateService,
    config_handle: Arc<RwLock<ConfigHandle>>,
    system_upgrade_service: SystemUpgradeService<F, T>,
}

// By hand: a derive would require the manager and the firmware index
// to be `Clone`, where only the handles to them are cloned.
impl<T: BmcManager, F: FirmwareIndex> Clone for InitialSetup<T, F> {
    fn clone(&self) -> Self {
        Self {
            manager: Arc::clone(&self.manager),
            in_progress: Arc::clone(&self.in_progress),
            state_service: self.state_service.clone(),
            config_handle: Arc::clone(&self.config_handle),
            system_upgrade_service: self.system_upgrade_service.clone(),
        }
    }
}

impl<T: BmcManager, F: FirmwareIndex> InitialSetup<T, F> {
    pub(crate) fn new(
        manager: Arc<T>,
        in_progress: Arc<AtomicBool>,
        config_handle: Arc<RwLock<ConfigHandle>>,
        system_upgrade_service: SystemUpgradeService<F, T>,
    ) -> Self {
        Self {
            manager,
            in_progress,
            state_service: StateService::new(),
            config_handle,
            system_upgrade_service,
        }
    }

    pub(crate) fn config_handle(&self) -> Arc<RwLock<ConfigHandle>> {
        self.config_handle.clone()
    }

    pub(crate) fn in_progress(&self) -> bool {
        self.in_progress.load(Ordering::Acquire)
    }

    pub(crate) fn connect_to_wifi(
        &self,
        config: WifiNetworkConfig,
        setup: SetupJoin,
    ) -> Result<(), WifiSetupError> {
        self.in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .map_err(|_| WifiSetupError::InProgress)?;

        let in_progress = self.in_progress.clone();
        let state_service = self.state_service.clone();
        let manager = self.manager.clone();

        tokio::task::spawn(async move {
            state_service.notify(InitSetupState::SwitchingUplink {
                uplink: Uplink::Wifi {
                    ssid: config.ssid.clone(),
                },
            });

            match setup {
                SetupJoin::Reconfiguration => {
                    Self::handle_wifi_reconfig(manager, config, &state_service).await;
                }
                SetupJoin::First => {
                    Self::handle_wifi_initial_setup(manager, config, &state_service).await;
                }
            }

            in_progress.store(false, Ordering::Release);
        });

        Ok(())
    }

    async fn handle_wifi_initial_setup(
        manager: Arc<T>,
        config: WifiNetworkConfig,
        state_service: &StateService,
    ) {
        let network = manager.network_manager();
        let Some(wifi) = network.wifi() else {
            warn!("WiFi initial setup not supported");
            state_service.notify(InitSetupState::UnexpectedError { restarting: false });
            return;
        };
        match wifi.wifi_initial_setup(config).await {
            Ok(()) => {
                state_service.notify(InitSetupState::WifiConnectionSuccess);
                info!("WiFi initial setup completed successfully");
            }
            Err(InitialSetupError::NotSupported) => {
                warn!("WiFi initial setup not supported");
                state_service.notify(InitSetupState::UnexpectedError { restarting: false });
            }
            Err(InitialSetupError::UnexpectedFailure(err)) => {
                warn!(
                    error = %err,
                    "Unexpected failure during WiFi initial setup, rebooting device"
                );
                Self::notify_failure_and_reboot(manager, state_service).await;
            }
            Err(InitialSetupError::WifiConnectionFailure(err)) => {
                warn!(error = %err, "Failed to connect to WiFi");
                state_service.notify(InitSetupState::WifiConnectionFailed);

                // Revert wifi settings
                if let Err(err) = wifi.revert_to_initial_setup().await {
                    warn!(error = %err, "Failed to revert to initial setup");
                    Self::notify_failure_and_reboot(manager, state_service).await;
                }
            }
        }
    }

    async fn handle_wifi_reconfig(
        manager: Arc<T>,
        config: WifiNetworkConfig,
        state_service: &StateService,
    ) {
        // For reconfiguration, we connect and then exit reconfig mode (return to Operational)
        let ssid = config.ssid.clone();
        let network = manager.network_manager();
        let Some(wifi) = network.wifi() else {
            warn!("WiFi reconfiguration not supported");
            state_service.notify(InitSetupState::UnexpectedError { restarting: false });
            return;
        };
        match wifi
            .wifi_save_and_connect(config.ssid, config.password, config.encryption)
            .await
        {
            Ok(()) => {
                info!(ssid = %ssid, "WiFi reconfiguration connection successful");
                // Exit reconfiguration mode (disables captive portal, removes flag)
                if let Err(err) = wifi.exit_wifi_reconfiguration().await {
                    warn!(error = %err, "Failed to exit wifi reconfiguration mode");
                    state_service.notify(InitSetupState::UnexpectedError { restarting: false });
                    return;
                }
                state_service.notify(InitSetupState::WifiReconfigSuccess);
                info!("WiFi reconfiguration completed successfully");
            }
            Err(err) => {
                warn!(error = %err, ssid = %ssid, "Failed to connect to WiFi during reconfiguration");
                state_service.notify(InitSetupState::WifiConnectionFailed);

                // Re-enable AP so user can try again
                if let Err(err) = wifi.enter_wifi_reconfiguration().await {
                    warn!(error = %err, "Failed to re-enable WiFi AP after failed connection");
                }
            }
        }
    }

    async fn notify_failure_and_reboot(manager: Arc<T>, state_service: &StateService) {
        state_service.notify(InitSetupState::UnexpectedError { restarting: true });
        tokio::time::sleep(REBOOT_SLEEP_DURATION).await;
        _ = manager.reboot().await;
    }

    pub(crate) fn subscribe(&self) -> Receiver<Option<InitSetupState>> {
        self.state_service.subscribe()
    }

    pub(crate) fn wifi_joins(&self) -> WifiJoins<T> {
        WifiJoins::new(
            self.manager.clone(),
            self.in_progress.clone(),
            self.state_service.clone(),
        )
    }

    async fn apply_device_settings(
        &self,
        config: DeviceSetupConfig,
    ) -> Result<(), DeviceSetupError> {
        let timezone = config.timezone;

        // NOTE: wait for the lock, never try_write: some task may be holding
        // the read lock at this moment and try_write would fail against it.
        let mut config_guard = self.config_handle.write().await;

        self.manager
            .set_timezone(timezone.clone())
            .await
            .map_err(DeviceSetupError::SetTimezone)?;

        info!(timezone = %timezone, "Device timezone configured");

        if config.system_password.is_some() {
            self.manager
                .set_password(config.system_password)
                .await
                .map_err(|error| DeviceSetupError::SetPassword(anyhow::Error::new(error)))?;

            info!("Device system password configured");
        }

        config_guard.set_date_format(config.date_format);
        config_guard.set_number_format(config.number_format);
        config_guard.set_time_system(config.time_system);
        config_guard.set_data_collection(config.data_collection);
        config_guard.set_temperature_unit(config.temperature_unit);
        config_guard.set_unit_system(config.unit_system);
        config_guard
            .save()
            .await
            .map_err(DeviceSetupError::SyncConfigData)?;

        info!(
            date_format = ?config.date_format,
            number_format = ?config.number_format,
            time_system = ?config.time_system,
            data_collection = config.data_collection,
            temperature_unit = ?config.temperature_unit,
            unit_system = ?config.unit_system,
            "Device configuration saved"
        );

        Ok(())
    }

    async fn enable_autoupgrade(&self) -> Result<(), DeviceSetupError> {
        // NOTE: wait for the lock, never try_write: some task may be holding
        // the read lock at this moment and try_write would fail against it.
        let mut config_guard = self.config_handle.write().await;
        let previous = config_guard.autoupgrade();
        let autoupgrade_config = self
            .system_upgrade_service
            .create_autoupgrade_config(true)
            .map_err(DeviceSetupError::EnableAutoUpgrade)?;
        config_guard.set_autoupgrade(autoupgrade_config);
        if let Err(err) = config_guard.save().await {
            config_guard.set_autoupgrade(previous);
            return Err(DeviceSetupError::SyncConfigData(err));
        }
        Ok(())
    }

    /// Finish setup once the device has advanced to Operational: schedule
    /// auto-upgrade, notify listeners, and kick off the first upgrade check.
    async fn finalize_setup(&self) {
        // The device already left SetupPending, so erroring out here would fail
        // a setup no client can retry; the saved config lets the next boot's
        // autoupgrade_init recover the schedule.
        if let Err(err) = self.system_upgrade_service.apply_autoupgrade(true).await {
            warn!(
                ?err,
                "Failed to schedule automatic upgrade checks; deferring to the next boot"
            );
        }

        self.state_service
            .notify(InitSetupState::DeviceSetupSuccess);

        // A fresh device should not wait up to two hours for its first check;
        // the setup flow ending implies the device is up and attended.
        self.system_upgrade_service.autoupgrade_check_now();
    }

    pub(crate) async fn setup_device(
        &self,
        config: DeviceSetupConfig,
    ) -> Result<(), DeviceSetupError> {
        self.apply_device_settings(config).await?;
        self.complete_setup().await?;
        info!("Device setup completed successfully");

        Ok(())
    }

    /// Leave the settings step with the settings the device already has.
    pub(crate) async fn finish_on_device(&self) -> Result<(), FinishOnDeviceError> {
        if HardwareProfile::for_product(self.manager.platform().product())
            .capabilities()
            .mining_supported
        {
            return Err(FinishOnDeviceError::MinerNeedsPool);
        }
        let state = self
            .manager
            .network_manager()
            .provisioning()
            .device_state()
            .await;
        if !at_settings_step(state) {
            return Err(FinishOnDeviceError::NotAtSettingsStep(state));
        }
        self.complete_setup().await?;
        info!("Device setup completed on the device with its saved settings");

        Ok(())
    }

    async fn complete_setup(&self) -> Result<(), DeviceSetupError> {
        self.enable_autoupgrade().await?;

        self.manager
            .network_manager()
            .provisioning()
            .advance()
            .await
            .map_err(DeviceSetupError::UpdateDeviceState)?;

        self.finalize_setup().await;
        Ok(())
    }

    /// Advance past WiFi setup without connecting, for a miner reachable over
    /// ethernet. Errors when ethernet is not connected.
    pub(crate) async fn skip_wifi(&self) -> Result<(), SkipWifiError> {
        if self
            .manager
            .network_manager()
            .ethernet_ipv4()
            .await
            .is_none()
        {
            return Err(SkipWifiError::NoEthernet);
        }
        self.in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .map_err(|_| SkipWifiError::InProgress)?;

        self.state_service.notify(InitSetupState::SwitchingUplink {
            uplink: Uplink::Ethernet,
        });

        let in_progress = self.in_progress.clone();
        let state_service = self.state_service.clone();
        let manager = self.manager.clone();
        tokio::spawn(async move {
            let network = manager.network_manager();
            let stopped = match network.wifi() {
                Some(wifi) => wifi.stop_wifi_ap().await,
                None => Ok(()),
            };
            let advanced = match stopped {
                Ok(()) => network.provisioning().advance().await,
                Err(err) => Err(err),
            };
            match advanced {
                Ok(()) => info!("Skipped WiFi setup; device reachable over ethernet"),
                Err(err) => {
                    error!(?err, "Failed to skip WiFi setup, rebooting device");
                    Self::notify_failure_and_reboot(manager, &state_service).await;
                }
            }
            in_progress.store(false, Ordering::Release);
        });
        Ok(())
    }

    pub(crate) async fn setup_miner(
        &self,
        params: MinerSetupParams,
    ) -> Result<(), DeviceSetupError> {
        let in_progress =
            SetupInProgress::new(&self.in_progress).ok_or(DeviceSetupError::InProgress)?;
        self.apply_device_settings(params.device).await?;

        write_custom_installation_config(
            &self.manager.custom_installation_config_path(),
            &params.pool,
        )
        .map_err(DeviceSetupError::WritePoolConfig)?;
        info!("Pool configuration written for first boot");

        let (done, outcome) = oneshot::channel();
        tokio::spawn(Self::finish_miner_setup(
            in_progress,
            self.manager.clone(),
            self.state_service.clone(),
            params.network,
            params.hostname,
            done,
        ));
        outcome.await.unwrap_or(Err(DeviceSetupError::NoOutcome))
    }

    /// Runs on its own task: the network restart drops the client's connection,
    /// and cancelling the request mid-restart would kill the restart script
    /// between its stop and start.
    async fn finish_miner_setup(
        _in_progress: SetupInProgress,
        manager: Arc<T>,
        state_service: StateService,
        network: Option<NetworkProtocolConfig>,
        hostname: Option<String>,
        done: oneshot::Sender<Result<(), DeviceSetupError>>,
    ) {
        if let Err(err) = leave_setup_pending(&*manager, network, hostname).await {
            if let Err(Err(unanswered)) = done.send(Err(err)) {
                warn!(error = ?unanswered, "Miner setup failed");
            }
            return;
        }

        match start_mining_services(&*manager).await {
            Ok(()) => {
                state_service.notify(InitSetupState::DeviceSetupSuccess);
                info!("Miner setup completed successfully");
                _ = done.send(Ok(()));
            }
            Err(err) => {
                error!(
                    error = %format_args!("{err:#}"),
                    "Failed to start the mining services, rebooting device"
                );
                _ = done.send(Err(DeviceSetupError::StartServices(err)));
                Self::notify_failure_and_reboot(manager, &state_service).await;
            }
        }
    }
}

/// Serve the device-info overlay's commands.
pub(crate) fn spawn_device_info_handler<T: BmcManager, F: FirmwareIndex>(
    compositor: Arc<dyn Compositor>,
    initial_setup: InitialSetup<T, F>,
) {
    let commands = compositor.device_info_receiver();
    tokio::spawn(async move {
        serve_device_info(commands, &initial_setup, &*compositor).await;
    });
}

async fn serve_device_info<T: BmcManager, F: FirmwareIndex>(
    mut commands: UnboundedReceiver<DeviceInfoCommand>,
    initial_setup: &InitialSetup<T, F>,
    compositor: &dyn Compositor,
) {
    while let Some(command) = commands.recv().await {
        match command {
            DeviceInfoCommand::FinishSetup => {
                if let Err(err) = initial_setup.finish_on_device().await {
                    warn!(
                        ?err,
                        "Finishing the setup on the device was not carried out"
                    );
                    if let Err(e) = compositor.broadcast_finish_setup_failed() {
                        warn!("broadcast_finish_setup_failed failed: {e}");
                    }
                }
            }
        }
    }
}

/// Holds the setup's `in_progress` flag and clears it when dropped,
/// so a setup that outlives its request still refuses a second one.
#[derive(Debug)]
struct SetupInProgress(Arc<AtomicBool>);

impl SetupInProgress {
    /// Creates a guard on `flag`, or `None` while another setup holds it.
    fn new(flag: &Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .ok()
            .map(|_| Self(Arc::clone(flag)))
    }
}

impl Drop for SetupInProgress {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

async fn leave_setup_pending<T: BmcManager>(
    manager: &T,
    network: Option<NetworkProtocolConfig>,
    hostname: Option<String>,
) -> Result<(), DeviceSetupError> {
    let network_manager = manager.network_manager();
    network_manager
        .apply_network_settings(network, hostname)
        .await
        .map_err(DeviceSetupError::ApplyNetwork)?;
    // Before advancing, so a loopback that never returns leaves the setup retryable.
    let waited = wait_until(LOOPBACK_TIMEOUT, || manager.loopback_ready())
        .await
        .map_err(|_| DeviceSetupError::NetworkNotReady)?;
    info!(?waited, "Loopback is up after the network restart");
    network_manager
        .provisioning()
        .advance()
        .await
        .map_err(DeviceSetupError::UpdateDeviceState)
}

/// Starts bosminer only once boser has written its config:
/// a bosminer without one saves its defaults, with no pools,
/// and boser then never seeds the setup's pool into the file.
async fn start_mining_services<T: BmcManager>(manager: &T) -> anyhow::Result<()> {
    let bosminer_config = manager.bosminer_config_path();
    manager
        .control_service("boser", &["start"])
        .await
        .context("failed to start boser")?;
    let waited = wait_until(BOSER_CONFIG_TIMEOUT, || bosminer_config.exists())
        .await
        .with_context(|| {
            format!(
                "boser wrote no {} within {BOSER_CONFIG_TIMEOUT:?}",
                bosminer_config.display()
            )
        })?;
    info!(?waited, "boser wrote its config");
    manager
        .control_service("bosminer", &["start"])
        .await
        .context("failed to start bosminer")
}

/// Returns how long `ready` took to hold.
async fn wait_until(
    timeout: Duration,
    mut ready: impl FnMut() -> bool,
) -> Result<Duration, tokio::time::error::Elapsed> {
    let started = tokio::time::Instant::now();
    tokio::time::timeout(timeout, async {
        while !ready() {
            tokio::time::sleep(READINESS_POLL).await;
        }
    })
    .await?;
    Ok(started.elapsed())
}

/// Wi-Fi joins on an operational device, reported on the device-info overlay's feed.
/// The browser that asked usually loses the device mid-join,
/// so the display is the only place left to read the outcome and new address.
/// A join holds the same guard as the setup joins:
/// two joins at once would each restore the station the other left behind.
#[derive(Clone, Debug)]
pub(crate) struct WifiJoins<T: BmcManager> {
    manager: Arc<T>,
    in_progress: Arc<AtomicBool>,
    state_service: StateService,
}

impl<T: BmcManager> WifiJoins<T> {
    pub(crate) fn new(
        manager: Arc<T>,
        in_progress: Arc<AtomicBool>,
        state_service: StateService,
    ) -> Self {
        Self {
            manager,
            in_progress,
            state_service,
        }
    }

    /// Starts joining `config` on its own task,
    /// so a caller that goes away mid-join does not take the join with it:
    /// the driver would skip restoring the previous station,
    /// and the overlay would wait on the connecting screen for an outcome.
    pub(crate) fn join(
        &self,
        config: WifiNetworkConfig,
    ) -> Result<JoinHandle<anyhow::Result<()>>, WifiSetupError> {
        self.in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .map_err(|_| WifiSetupError::InProgress)?;

        let in_progress = self.in_progress.clone();
        let state_service = self.state_service.clone();
        let manager = self.manager.clone();
        Ok(tokio::spawn(async move {
            let ssid = config.ssid.clone();
            state_service.notify(InitSetupState::SwitchingUplink {
                uplink: Uplink::Wifi { ssid: ssid.clone() },
            });
            let joined = match manager.network_manager().wifi() {
                Some(wifi) => {
                    wifi.wifi_save_and_connect(config.ssid, config.password, config.encryption)
                        .await
                }
                None => Err(anyhow::anyhow!("Wi-Fi is not supported on this device")),
            };
            match &joined {
                Ok(()) => {
                    info!(ssid = %ssid, "Wi-Fi join completed successfully");
                    state_service.notify(InitSetupState::WifiConnectionSuccess);
                }
                Err(err) => {
                    warn!(error = %format_args!("{err:#}"), ssid = %ssid, "Failed to join Wi-Fi");
                    state_service.notify(InitSetupState::WifiConnectionFailed);
                }
            }
            in_progress.store(false, Ordering::Release);
            joined
        }))
    }
}

#[derive(Error, Debug)]
pub(crate) enum WifiSetupError {
    #[error("WiFi setup is in progress")]
    InProgress,
}

#[derive(Error, Debug)]
pub(crate) enum SkipWifiError {
    #[error("Ethernet is not connected; WiFi setup is required")]
    NoEthernet,
    #[error("WiFi setup is in progress")]
    InProgress,
}

#[derive(Error, Debug)]
pub(crate) enum DeviceSetupError {
    #[error("The miner setup is already in progress")]
    InProgress,
    #[error("Failed to set timezone, error: {0}")]
    SetTimezone(#[source] anyhow::Error),
    #[error("Failed to set password, error: {0}")]
    SetPassword(#[source] anyhow::Error),
    #[error("Failed to save data to config, error: {0}")]
    SyncConfigData(#[source] anyhow::Error),
    #[error("Failed to update device state, error: {0}")]
    UpdateDeviceState(#[source] anyhow::Error),
    #[error("Failed to enable AutoUpgrade, error: {0}")]
    EnableAutoUpgrade(#[source] anyhow::Error),
    #[error("Failed to apply network configuration, error: {0}")]
    ApplyNetwork(#[source] anyhow::Error),
    #[error(
        "Loopback did not come back within {:?} of the network restart",
        LOOPBACK_TIMEOUT
    )]
    NetworkNotReady,
    #[error("Failed to write pool configuration, error: {0}")]
    WritePoolConfig(#[source] anyhow::Error),
    #[error("Failed to start mining services, error: {0}")]
    StartServices(#[source] anyhow::Error),
    #[error("The miner setup task ended without reporting an outcome")]
    NoOutcome,
}

/// Whether the setup waits for the device's settings.
pub(crate) fn at_settings_step(state: BmcState) -> bool {
    match state {
        BmcState::SetupPending => true,
        BmcState::FactoryDefault
        | BmcState::WifiReconfiguration
        | BmcState::Operational
        | BmcState::Unsupported => false,
    }
}

#[derive(Error, Debug)]
pub(crate) enum FinishOnDeviceError {
    #[error("A miner needs its pool from the settings page")]
    MinerNeedsPool,
    #[error("The device is at the {0} step, not at the device settings")]
    NotAtSettingsStep(BmcState),
    #[error(transparent)]
    Setup(#[from] DeviceSetupError),
}

#[derive(PartialEq, Debug, Clone)]
pub enum InitSetupState {
    SwitchingUplink {
        uplink: Uplink,
    },
    WifiConnectionSuccess,
    WifiConnectionFailed,
    WifiReconfigSuccess,
    /// Setup cannot continue. `restarting` says whether bmc resolves it
    /// by restarting or resetting the device, which is what decides
    /// whether the screen waits it out or asks the user to act.
    UnexpectedError {
        restarting: bool,
    },
    DeviceSetupSuccess,
}

/// The uplink the device keeps once the setup AP is gone.
#[derive(PartialEq, Debug, Clone)]
pub enum Uplink {
    Ethernet,
    Wifi { ssid: String },
}

#[derive(Debug)]
pub(crate) struct DeviceSetupConfig {
    pub(crate) timezone: Timezone,
    pub(crate) system_password: Option<String>,
    pub(crate) time_system: TimeSystem,
    pub(crate) date_format: DateFormat,
    pub(crate) number_format: NumberFormat,
    pub(crate) data_collection: bool,
    pub(crate) temperature_unit: TemperatureUnit,
    pub(crate) unit_system: UnitSystem,
}

/// A single mining pool collected during miner setup.
#[derive(Debug)]
pub(crate) struct PoolEntry {
    pub(crate) url: String,
    pub(crate) user: String,
    pub(crate) password: Option<String>,
}

/// Step-2 configuration for a miner (BMM101): the shared device settings
/// (localization + password) plus network and the mining pool.
#[derive(Debug)]
pub(crate) struct MinerSetupParams {
    pub(crate) device: DeviceSetupConfig,
    pub(crate) network: Option<NetworkProtocolConfig>,
    pub(crate) hostname: Option<String>,
    pub(crate) pool: PoolEntry,
}

#[derive(serde::Serialize)]
struct CustomInstallationConfig {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pools: Vec<CustomInstallationPool>,
}

#[derive(serde::Serialize)]
struct CustomInstallationPool {
    url: String,
    user: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<String>,
}

/// Write the pool into the custom-installation config file boser consumes.
fn write_custom_installation_config(
    path: &std::path::Path,
    pool: &PoolEntry,
) -> anyhow::Result<()> {
    let config = CustomInstallationConfig {
        pools: vec![CustomInstallationPool {
            url: pool.url.clone(),
            user: pool.user.clone(),
            password: pool.password.clone(),
        }],
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&config)?)?;
    Ok(())
}

#[cfg(test)]
mod tests;
