// Copyright (C) 2026  Braiins Systems s.r.o.
//
// This file is part of Braiins Open-Source Initiative (BOSI).
//
// BOSI is free software: you can redistribute it and/or modify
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
// Please, keep in mind that we may also license BOSI or any part thereof
// under a proprietary license. For more information on the terms and conditions
// of such proprietary license or if you have any other questions, please
// contact us at opensource@braiins.com.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use bmc_net_types::network::{
    IfaceData, InitialSetupError, NetworkInfo, NetworkProtocolConfig, WifiData, WifiEvent,
    WifiNetworkConfig,
};
use bmc_net_types::wifi::{EncryptionType, WifiConfiguration, WifiMode, WifiScanItem, WifiStatus};
use tokio::sync::{Notify, broadcast};

use crate::openwrt::SetupApOwner;
use crate::provisioning::{MockProvisioningState, ProvisioningState};
use crate::{NetworkConfig, NetworkManager, SetupApClient, WifiControl};

/// What reading the mock's setup AP client gives while the AP is up.
#[derive(Debug, Clone, Copy)]
enum ClientReading {
    Joined,
    Absent,
    /// No answer ever comes, as from a stuck `ubus` call.
    Hangs,
}

/// Stateful in-memory [`NetworkManager`] for mock platforms and tests: setters
/// update observable state, so callers can exercise the config and
/// provisioning state-machine contracts rather than reading back constants.
#[derive(Debug)]
pub struct MockNetworkManager {
    hostname: Mutex<Option<String>>,
    network_config: Mutex<NetworkProtocolConfig>,
    connected_wifi: Mutex<Option<WifiNetworkConfig>>,
    /// Whether a join fails, as one with a wrong password does:
    /// [`WifiControl::wifi_save_and_connect`] and [`WifiControl::wifi_initial_setup`] alike.
    join_fails: bool,
    /// Holds every [`WifiControl::wifi_save_and_connect`] until notified,
    /// so a test can act while a join is in flight.
    join_gate: Option<Arc<Notify>>,
    /// What [`WifiControl::saved_networks`] reports; empty unless seeded.
    saved_networks: Mutex<Vec<WifiStatus>>,
    wifi_enabled: Mutex<bool>,
    wifi_event_sender: broadcast::Sender<WifiEvent>,
    provisioning: MockProvisioningState,
    /// Host the mock captive portal redirects to. `None` leaves the HTTP
    /// handler falling back to the request's own `Host` header, which does not
    /// exercise the redirect; bmc-mock sets its own `localhost:<port>`.
    captive_portal_host: Mutex<Option<String>>,
    /// What [`NetworkConfig::ethernet_ipv4`] reports.
    /// The trait's default reads the host's real `eth0`, which no test wants to depend on.
    ethernet_ipv4: Mutex<Option<Ipv4Addr>>,
    /// Who raises the setup AP, or `None` on a board without Wi-Fi,
    /// where [`NetworkManager::wifi`] does not answer.
    wifi: Option<SetupApOwner>,
    setup_ap_client: Mutex<ClientReading>,
    /// Signalled after every successful hostname write; see
    /// [`NetworkConfig::hostname_change_notifier`].
    hostname_changed: Arc<Notify>,
}

/// What a mock scan finds, one entry per name
/// and encryption as the real drivers report it, strongest first.
///
/// It holds the setup AP's own name, a name broadcast with two encryptions,
/// open and secured networks across the signal bands, a name with diacritics,
/// one at the 32-byte SSID limit, and enough for several pages.
const MOCK_SCAN: &[(&str, i32, EncryptionType)] = &[
    ("Home", -42, EncryptionType::Wpa2_3),
    ("MockAP", -50, EncryptionType::Wpa2),
    ("Workshop", -55, EncryptionType::Wpa1_2),
    ("Cafe Guest", -58, EncryptionType::None),
    ("Office", -63, EncryptionType::Wpa2),
    ("Home", -67, EncryptionType::Wpa2),
    ("Žluťoučký kůň", -69, EncryptionType::Wpa2),
    ("Neighbour 5G", -71, EncryptionType::Wpa2_3),
    (
        "ThisNetworkNameIsThirtyTwoBytes!",
        -74,
        EncryptionType::Wpa2,
    ),
    ("Library Free Wi-Fi", -79, EncryptionType::None),
    ("Printer-Setup", -84, EncryptionType::None),
];

/// Capacity of the mock WiFi event channel: enough for a scan's
/// start/end pair to be buffered for a listener that is momentarily behind.
const WIFI_EVENTS_CAPACITY: usize = 4;

impl Default for MockNetworkManager {
    fn default() -> Self {
        Self {
            hostname: Mutex::new(Some("mock".to_owned())),
            network_config: Mutex::new(NetworkProtocolConfig::Dhcp),
            connected_wifi: Mutex::new(None),
            join_fails: false,
            join_gate: None,
            saved_networks: Mutex::new(Vec::new()),
            wifi_enabled: Mutex::new(true),
            wifi_event_sender: broadcast::channel(WIFI_EVENTS_CAPACITY).0,
            provisioning: MockProvisioningState::default(),
            captive_portal_host: Mutex::new(None),
            ethernet_ipv4: Mutex::new(None),
            wifi: Some(SetupApOwner::Platform),
            setup_ap_client: Mutex::new(ClientReading::Absent),
            hostname_changed: Arc::new(Notify::new()),
        }
    }
}

impl MockNetworkManager {
    /// Builds a mock seeded with a provisioning state, so callers (e.g.
    /// bmc-mock) can start it factory-default or setup-pending.
    #[must_use]
    pub fn with_provisioning(factory_default: bool, setup_pending: bool) -> Self {
        Self {
            provisioning: MockProvisioningState::new(factory_default, setup_pending),
            ..Self::default()
        }
    }

    /// Saves an enabled station network for `ssid`, as a device configured
    /// for it reports one from [`WifiControl::saved_networks`].
    #[must_use]
    pub fn with_saved_station(self, ssid: impl Into<String>) -> Self {
        lock(&self.saved_networks).push(WifiStatus {
            enabled: true,
            configuration: Some(WifiConfiguration {
                mode: WifiMode::Station,
                ssid: ssid.into(),
                ..WifiConfiguration::default()
            }),
            sta_link_state: None,
        });
        self
    }

    /// Makes every join fail.
    /// [`WifiControl::wifi_save_and_connect`] keeps the station it had,
    /// as the real drivers do, and [`WifiControl::wifi_initial_setup`]
    /// leaves the device in its setup.
    #[must_use]
    pub fn with_failing_join(self) -> Self {
        Self {
            join_fails: true,
            ..self
        }
    }

    /// Makes every [`WifiControl::wifi_save_and_connect`] wait for `gate`
    /// before it finishes, as a real join waits on the radio.
    #[must_use]
    pub fn with_join_gate(self, gate: Arc<Notify>) -> Self {
        Self {
            join_gate: Some(gate),
            ..self
        }
    }

    /// Takes the Wi-Fi away, as on a board with only a cable.
    #[must_use]
    pub fn without_wifi(self) -> Self {
        Self { wifi: None, ..self }
    }

    /// Gives the board Wi-Fi whose setup AP `owner` raises,
    /// and so decides whether a cable parks it.
    #[must_use]
    pub fn with_setup_ap_owner(self, owner: SetupApOwner) -> Self {
        Self {
            wifi: Some(owner),
            ..self
        }
    }

    /// Sets the host [`WifiControl::captive_portal_redirect_host`] reports, so
    /// the captive-portal redirect is exercisable against the mock.
    #[must_use]
    pub fn with_captive_portal_host(self, host: impl Into<String>) -> Self {
        *lock(&self.captive_portal_host) = Some(host.into());
        self
    }

    /// Plugs a cable into the mock, or pulls it out again with `None`:
    /// [`NetworkConfig::ethernet_ipv4`] reports `ip` from now on.
    /// Takes `&self` because a cable goes in and out while something already
    /// holds the manager, which is the half of it a builder cannot reach.
    pub fn publish_ethernet_ipv4(&self, ip: Option<Ipv4Addr>) {
        *lock(&self.ethernet_ipv4) = ip;
    }

    /// Joins a client to the mock's setup AP,
    /// or lets it leave with `false`.
    pub fn publish_setup_ap_client(&self, joined: bool) {
        *lock(&self.setup_ap_client) = if joined {
            ClientReading::Joined
        } else {
            ClientReading::Absent
        };
    }

    /// Hangs every reading of the setup AP's client from now on.
    pub fn stall_setup_ap_client(&self) {
        *lock(&self.setup_ap_client) = ClientReading::Hangs;
    }
}

fn lock<T>(guard: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    guard.lock().expect("BUG: mock network state lock poisoned")
}

#[async_trait]
impl NetworkConfig for MockNetworkManager {
    async fn hostname(&self) -> Option<String> {
        lock(&self.hostname).clone()
    }

    fn mac_address(&self) -> Option<String> {
        Some("02:00:00:00:00:01".to_owned())
    }

    async fn ip_address(&self) -> Option<IpAddr> {
        Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }

    async fn ethernet_ipv4(&self) -> Option<Ipv4Addr> {
        *lock(&self.ethernet_ipv4)
    }

    async fn network_config(&self) -> Option<NetworkProtocolConfig> {
        Some(lock(&self.network_config).clone())
    }

    async fn set_network_config(&self, config: NetworkProtocolConfig) -> anyhow::Result<()> {
        *lock(&self.network_config) = config;
        Ok(())
    }

    async fn set_hostname(&self, hostname: String) -> anyhow::Result<()> {
        crate::validate_hostname(&hostname)?;
        *lock(&self.hostname) = Some(hostname);
        self.hostname_changed.notify_one();
        Ok(())
    }

    async fn network_info(&self) -> anyhow::Result<NetworkInfo> {
        Ok(NetworkInfo {
            hostname: self.hostname().await,
            mac_address: self.mac_address().and_then(|mac| mac.parse().ok()),
            ..NetworkInfo::default()
        })
    }

    fn eth_data(&self) -> IfaceData {
        IfaceData::default()
    }

    fn hostname_change_notifier(&self) -> Arc<Notify> {
        self.hostname_changed.clone()
    }
}

#[async_trait]
impl WifiControl for MockNetworkManager {
    async fn scan(&self) -> anyhow::Result<Vec<WifiScanItem>> {
        // Bracket the scan with the same events the real managers emit, so the
        // LED and widget scan listeners fire in mock runs too.
        let _ = self.wifi_event_sender.send(WifiEvent::ScanStarted);
        let items = MOCK_SCAN
            .iter()
            .map(|(ssid, signal_dbm, encryption)| {
                WifiScanItem::new((*ssid).to_owned(), *signal_dbm, *encryption)
            })
            .collect();
        let _ = self.wifi_event_sender.send(WifiEvent::ScanEnded);
        Ok(items)
    }

    async fn status(&self) -> anyhow::Result<WifiData> {
        // The mock simulates a station that reached the network, with the
        // address `ip_address` reports. Reflect the stored radio flag and the
        // connected network so `set_wifi_enabled` and a setup are observable.
        let configuration = lock(&self.connected_wifi).as_ref().map_or_else(
            || WifiConfiguration {
                ssid: "MockAP".to_owned(),
                ..WifiConfiguration::default()
            },
            |config| WifiConfiguration {
                mode: WifiMode::Station,
                ssid: config.ssid.clone(),
                encryption_type: config.encryption,
            },
        );
        Ok(WifiData {
            iface: IfaceData {
                ip: self.ip_address().await,
                mac: self.mac_address().and_then(|mac| mac.parse().ok()),
            },
            status: WifiStatus {
                enabled: *lock(&self.wifi_enabled),
                configuration: Some(configuration),
                ..WifiStatus::default()
            },
        })
    }

    async fn saved_networks(&self) -> anyhow::Result<Vec<WifiStatus>> {
        Ok(lock(&self.saved_networks).clone())
    }

    async fn ap_ssid(&self) -> Option<String> {
        Some("MockAP".to_owned())
    }

    async fn ssid(&self) -> anyhow::Result<String> {
        Ok(lock(&self.connected_wifi)
            .as_ref()
            .map_or_else(|| "MockAP".to_owned(), |config| config.ssid.clone()))
    }

    async fn wifi_save_and_connect(
        &self,
        ssid: String,
        password: Option<String>,
        encryption: EncryptionType,
    ) -> anyhow::Result<()> {
        if let Some(gate) = &self.join_gate {
            gate.notified().await;
        }
        if self.join_fails {
            anyhow::bail!("mock join to {ssid} failed");
        }
        *lock(&self.connected_wifi) = Some(WifiNetworkConfig {
            ssid,
            password,
            encryption,
        });
        Ok(())
    }

    async fn set_wifi_enabled(&self, enable: bool) -> anyhow::Result<()> {
        *lock(&self.wifi_enabled) = enable;
        Ok(())
    }

    async fn init_wifi_ap(&self) -> anyhow::Result<()> {
        Ok(())
    }

    async fn stop_wifi_ap(&self) -> anyhow::Result<()> {
        Ok(())
    }

    async fn wifi_initial_setup(&self, config: WifiNetworkConfig) -> Result<(), InitialSetupError> {
        if self.join_fails {
            return Err(InitialSetupError::WifiConnectionFailure(format!(
                "mock join to {} failed",
                config.ssid
            )));
        }
        *lock(&self.connected_wifi) = Some(config);
        self.provisioning
            .advance()
            .await
            .map_err(|e| InitialSetupError::UnexpectedFailure(e.to_string()))
    }

    async fn revert_to_initial_setup(&self) -> Result<(), InitialSetupError> {
        self.provisioning.publish_setup_ap_active(true);
        Ok(())
    }

    async fn enter_wifi_reconfiguration(&self) -> Result<(), InitialSetupError> {
        self.provisioning
            .mark_wifi_reconfig()
            .await
            .map_err(|e| InitialSetupError::UnexpectedFailure(e.to_string()))?;
        // The mock has no radio to wait for, so the AP is up as soon as the
        // flag moves; announce it here for the same reason the UCI backend
        // announces it after activation.
        self.provisioning.publish_setup_ap_active(true);
        Ok(())
    }

    async fn exit_wifi_reconfiguration(&self) -> Result<(), InitialSetupError> {
        self.provisioning
            .clear_wifi_reconfig()
            .await
            .map_err(|e| InitialSetupError::UnexpectedFailure(e.to_string()))
    }

    async fn captive_portal_redirect_host(&self) -> Option<String> {
        lock(&self.captive_portal_host).clone()
    }

    async fn setup_ap_up(&self) -> bool {
        *self.provisioning.watch_setup_ap_active().borrow()
    }

    async fn setup_ap_client(&self) -> SetupApClient {
        // A down AP may leave the real radio without an answer.
        if !self.setup_ap_up().await {
            return SetupApClient::Unknown;
        }
        let reading = *lock(&self.setup_ap_client);
        match reading {
            ClientReading::Joined => SetupApClient::Joined,
            ClientReading::Absent => SetupApClient::Absent,
            ClientReading::Hangs => std::future::pending().await,
        }
    }

    fn cable_parks_setup_ap(&self) -> bool {
        self.wifi == Some(SetupApOwner::Platform)
    }

    fn subscribe_wifi_events(&self) -> broadcast::Receiver<WifiEvent> {
        self.wifi_event_sender.subscribe()
    }
}

impl NetworkManager for MockNetworkManager {
    fn wifi(&self) -> Option<&dyn WifiControl> {
        self.wifi.map(|_| self as &dyn WifiControl)
    }

    fn provisioning(&self) -> &dyn ProvisioningState {
        &self.provisioning
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bmc_net_types::network::BmcState;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("BUG: failed to build test runtime")
            .block_on(future)
    }

    #[test]
    fn a_failing_first_join_leaves_the_device_in_its_setup() {
        block_on(async {
            let mock = MockNetworkManager::with_provisioning(true, false).with_failing_join();
            let joined = mock
                .wifi_initial_setup(WifiNetworkConfig {
                    ssid: "Home".to_owned(),
                    password: Some("pass".to_owned()),
                    encryption: EncryptionType::Wpa2,
                })
                .await;
            assert!(
                matches!(joined, Err(InitialSetupError::WifiConnectionFailure(_))),
                "{joined:?}"
            );
            assert_eq!(
                mock.provisioning().device_state().await,
                BmcState::FactoryDefault
            );
        });
    }

    #[test]
    fn the_setup_ap_follows_the_provisioning_watch() {
        block_on(async {
            let mock = MockNetworkManager::with_provisioning(true, false);
            assert!(mock.setup_ap_up().await, "factory default runs the AP");
            mock.provisioning().publish_setup_ap_active(false);
            assert!(!mock.setup_ap_up().await);
        });
    }

    #[test]
    fn setters_and_provisioning_transitions_are_observable() {
        block_on(async {
            let mock = MockNetworkManager {
                provisioning: MockProvisioningState::new(true, false),
                ..MockNetworkManager::default()
            };

            // Hostname setter is observable.
            mock.set_hostname("deck".to_owned())
                .await
                .expect("set hostname");
            assert_eq!(mock.hostname().await.as_deref(), Some("deck"));

            // The provisioning state machine advances observably, and mirrors
            // the device's FactoryDefault -> SetupPending -> Operational path.
            assert_eq!(
                mock.provisioning().device_state().await,
                BmcState::FactoryDefault
            );
            mock.provisioning().advance().await.expect("advance");
            assert_eq!(
                mock.provisioning().device_state().await,
                BmcState::SetupPending
            );
            mock.provisioning().advance().await.expect("advance");
            assert_eq!(
                mock.provisioning().device_state().await,
                BmcState::Operational
            );
        });
    }
}
