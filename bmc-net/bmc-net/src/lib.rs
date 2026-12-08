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

//! Platform-independent network management for the `bmc-net` crate set.
//!
//! The [`NetworkManager`] trait is the single entry point: it abstracts WiFi,
//! ethernet/static-IP configuration, the factory-default/setup state machine,
//! and the setup captive portal. Concrete backends live in submodules
//! ([`openwrt`], [`buildroot`], and the [`mock`] test double) and are selected
//! by the platform. Consumers (the display binary and `boser`) depend only on
//! the trait, so networking behaviour is shared across products.
//!
//! Fallible methods return [`anyhow::Result`] for general failures, except the
//! interactive setup flow, which uses the typed
//! [`InitialSetupError`](bmc_net_types::network::InitialSetupError) so callers
//! can distinguish "unsupported" from a connection failure.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use async_trait::async_trait;
use get_if_addrs::{IfAddr, Interface};
use tokio::sync::Notify;

pub mod buildroot;
mod command;
pub mod mock;
pub mod openwrt;
pub mod provisioning;
use bmc_net_types::network::{
    HostnameError, IfaceData, InitialSetupError, NetworkInfo, NetworkProtocol,
    NetworkProtocolConfig, WifiData, WifiEvent, WifiNetworkConfig,
};
use bmc_net_types::wifi::{EncryptionType, WifiScanItem, WifiStatus};
use tokio::sync::broadcast;

/// Ethernet/static-IP configuration and interface facts. Every backend
/// implements this; it is the always-present half of [`NetworkManager`].
///
/// Read-only accessors return `Option`, where `None` means "not
/// available/unconfigured on this platform" rather than an error.
#[async_trait]
pub trait NetworkConfig: Send + Sync + std::fmt::Debug {
    /// System hostname, if one is configured.
    async fn hostname(&self) -> Option<String>;
    /// MAC address of the primary interface, formatted as `aa:bb:cc:dd:ee:ff`.
    fn mac_address(&self) -> Option<String>;
    /// Current IPv4/IPv6 address of the primary interface, if any.
    async fn ip_address(&self) -> Option<IpAddr>;
    /// Current network protocol configuration (DHCP or static), if configured.
    async fn network_config(&self) -> Option<NetworkProtocolConfig>;
    /// Just which protocol is configured, without the static-address detail.
    ///
    /// Backends override this when they can answer it more cheaply than by
    /// reading the whole configuration — the UCI backend needs one `uci get`
    /// here versus five for [`network_config`].
    ///
    /// [`network_config`]: NetworkConfig::network_config
    async fn network_protocol(&self) -> Option<NetworkProtocol> {
        self.network_config()
            .await
            .as_ref()
            .map(NetworkProtocol::from)
    }
    /// Applies a new network protocol configuration; see
    /// [`apply_network_settings`] for what `Ok` guarantees.
    ///
    /// [`apply_network_settings`]: NetworkConfig::apply_network_settings
    async fn set_network_config(&self, config: NetworkProtocolConfig) -> anyhow::Result<()>;
    /// Sets the system hostname; see [`apply_network_settings`] for what `Ok`
    /// guarantees.
    ///
    /// [`apply_network_settings`]: NetworkConfig::apply_network_settings
    async fn set_hostname(&self, hostname: String) -> anyhow::Result<()>;
    /// Applies a protocol configuration and/or a hostname in a single pass.
    ///
    /// Callers changing both must use this rather than calling
    /// [`set_network_config`] and [`set_hostname`] in sequence: each restarts
    /// networking on its own, so back-to-back calls disrupt the link twice and
    /// leave the device half-configured if interrupted in between. Backends
    /// override this to write both in one transaction and restart once.
    ///
    /// `Ok` means the configuration is stored. Whether the network restart
    /// that puts it into effect has already run is backend-specific: the UCI
    /// backend restarts inline and reports its failure, the buildroot backend
    /// answers first and restarts detached, logging a failure. Callers can
    /// therefore promise "stored, taking effect", not "in effect".
    ///
    /// [`set_network_config`]: NetworkConfig::set_network_config
    /// [`set_hostname`]: NetworkConfig::set_hostname
    async fn apply_network_settings(
        &self,
        config: Option<NetworkProtocolConfig>,
        hostname: Option<String>,
    ) -> anyhow::Result<()> {
        if let Some(config) = config {
            self.set_network_config(config).await?;
        }
        if let Some(hostname) = hostname {
            self.set_hostname(hostname).await?;
        }
        Ok(())
    }
    /// Aggregated interface/hostname/DNS/gateway snapshot for display and PAPI.
    async fn network_info(&self) -> anyhow::Result<NetworkInfo>;
    /// Interface data (IP + MAC) for the manager's primary interface.
    ///
    /// Blocking `getifaddrs(3)` walk; avoid on latency-sensitive async paths.
    fn eth_data(&self) -> IfaceData;
    /// Notified after every successful hostname write, so consumers that
    /// advertise the hostname (the mDNS responder) follow renames without
    /// polling and without every caller having to remember to signal.
    fn hostname_change_notifier(&self) -> Arc<Notify>;

    /// Address the device is reachable at over its ethernet port:
    /// a routable IPv4 while the cable is in. `None` without a link,
    /// or while the port holds only a link-local address from a failed DHCP.
    async fn ethernet_ipv4(&self) -> Option<Ipv4Addr> {
        tokio::task::spawn_blocking(|| {
            let interfaces = get_if_addrs::get_if_addrs().ok()?;
            let name = bmc_net_drv::DEFAULT_ETH_INTERFACE;
            wired_ipv4(&interfaces, name, bmc_net_observe::carrier_up(name))
        })
        .await
        .expect("BUG: ethernet interface lookup task panicked")
    }
}

/// Whether any interface holds `address`.
/// The setup AP's address is bound only between `ifup wifi_ap` and `ifdown wifi_ap`,
/// so where the platform's hotplug owns the AP it answers whether the AP is up
/// without asking the radio.
#[must_use]
pub(crate) fn holds_address(interfaces: &[Interface], address: Ipv4Addr) -> bool {
    interfaces.iter().any(|iface| match &iface.addr {
        IfAddr::V4(v4) => v4.ip == address,
        IfAddr::V6(_) => false,
    })
}

/// The routable IPv4 on `name`, or `None` when the link is down:
/// a static address survives an unplugged cable
/// and must not be advertised as a way to reach the device.
#[must_use]
fn wired_ipv4(interfaces: &[Interface], name: &str, carrier: bool) -> Option<Ipv4Addr> {
    if !carrier {
        return None;
    }
    interfaces
        .iter()
        .filter(|iface| iface.name == name)
        .find_map(|iface| match &iface.addr {
            IfAddr::V4(v4) if bmc_net_observe::is_routable(v4.ip) => Some(v4.ip),
            IfAddr::V4(_) | IfAddr::V6(_) => None,
        })
}

/// Whether a client has joined the setup AP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupApClient {
    Joined,
    /// Nobody is on the AP, or the radio answers in station mode.
    Absent,
    /// No answer: the radio did not give one, as while it reloads,
    /// or the backend cannot tell, as the ESP32's cannot.
    Unknown,
}

/// Optional WiFi capability: station scan/connect, the setup access point, and
/// the setup captive portal. Reached through [`NetworkManager::wifi`], which is
/// `None` on boards without WiFi, so callers discover support without catching
/// an error.
#[async_trait]
pub trait WifiControl: Send + Sync + std::fmt::Debug {
    /// Scans for visible access points.
    async fn scan(&self) -> anyhow::Result<Vec<WifiScanItem>>;
    /// Current WiFi status (mode, configuration, station link).
    async fn status(&self) -> anyhow::Result<WifiData>;
    /// Status of every saved WiFi network.
    async fn saved_networks(&self) -> anyhow::Result<Vec<WifiStatus>>;
    /// SSID of the access point the device is currently advertising, or `None`
    /// when no AP is up.
    ///
    /// Unlike [`ssid`], this never falls back to the joined station network, so
    /// callers that must show the *setup AP* name (the display's settings tray)
    /// cannot accidentally advertise the station SSID while the AP is still
    /// coming up.
    ///
    /// [`ssid`]: WifiControl::ssid
    async fn ap_ssid(&self) -> Option<String>;
    /// SSID the device currently advertises (AP) or is joined to (station).
    async fn ssid(&self) -> anyhow::Result<String>;
    /// Saves the given credentials and connects to the network in station mode.
    async fn wifi_save_and_connect(
        &self,
        ssid: String,
        password: Option<String>,
        encryption: EncryptionType,
    ) -> anyhow::Result<()>;
    /// Enables or disables the WiFi radio.
    async fn set_wifi_enabled(&self, enable: bool) -> anyhow::Result<()>;
    /// Brings up the WiFi access point using the current configuration.
    async fn init_wifi_ap(&self) -> anyhow::Result<()>;
    /// Brings the WiFi access point down (symmetric to [`init_wifi_ap`]) and
    /// disables the setup captive portal if it was active. Idempotent: a no-op
    /// when no AP is up.
    ///
    /// [`init_wifi_ap`]: WifiControl::init_wifi_ap
    async fn stop_wifi_ap(&self) -> anyhow::Result<()>;
    /// Runs first-time WiFi setup with the supplied credentials.
    async fn wifi_initial_setup(&self, config: WifiNetworkConfig) -> Result<(), InitialSetupError>;
    /// Reverts to the initial setup AP (only valid while factory-default).
    async fn revert_to_initial_setup(&self) -> Result<(), InitialSetupError>;
    /// Enters WiFi-reconfiguration mode (setup AP + captive portal).
    async fn enter_wifi_reconfiguration(&self) -> Result<(), InitialSetupError>;
    /// Leaves WiFi-reconfiguration mode; a no-op if not currently in it.
    async fn exit_wifi_reconfiguration(&self) -> Result<(), InitialSetupError>;
    /// Host that the captive portal should redirect clients to, if active.
    async fn captive_portal_redirect_host(&self) -> Option<String>;
    /// Whether the setup AP is up right now, as judged by whatever owns the AP
    /// on this board: the provisioning state where bmc raises it, the AP's
    /// address being bound where the platform's hotplug does.
    /// [`ap_ssid`] reads configuration,
    /// which outlives an AP the platform's hotplug has taken down behind bmc's back.
    ///
    /// [`ap_ssid`]: WifiControl::ap_ssid
    async fn setup_ap_up(&self) -> bool;
    /// Whether a client is on the setup AP, as the radio answers right now.
    async fn setup_ap_client(&self) -> SetupApClient;
    /// Whether plugging in a cable takes the setup AP down in the first setup,
    /// as it does where the platform's hotplug owns the AP.
    fn cable_parks_setup_ap(&self) -> bool;
    /// Subscribes to WiFi lifecycle events (scan start/end).
    fn subscribe_wifi_events(&self) -> broadcast::Receiver<WifiEvent>;
}

/// Platform network facade composing the always-present [`NetworkConfig`] with
/// the optional [`WifiControl`] capability and the [`ProvisioningState`] state
/// machine, so networking behaviour is shared across the display binary and
/// boser.
///
/// [`ProvisioningState`]: crate::provisioning::ProvisioningState
pub trait NetworkManager: NetworkConfig {
    /// The WiFi control surface, or `None` on boards without WiFi.
    fn wifi(&self) -> Option<&dyn WifiControl>;
    /// The device provisioning state machine (factory-default/setup/reconfig).
    fn provisioning(&self) -> &dyn crate::provisioning::ProvisioningState;

    /// The WiFi control surface, erroring instead of returning `None` when the
    /// board has no WiFi — for callers that require it and want a message.
    fn require_wifi(&self) -> anyhow::Result<&dyn WifiControl> {
        self.wifi()
            .ok_or_else(|| bmc_net_types::wifi::WifiUnsupportedError.into())
    }
}

/// The WiFi interface's address while it is in station mode, i.e. the device's
/// uplink.
///
/// Narrower than [`NetworkConfig::ip_address`], which answers "is anything
/// addressable" and is right for the captive-portal host but not for "did this
/// device get onto the network".
///
/// `Ok(None)` is a confirmed absence: the interface is a station and holds no
/// address. `Err` is "unknown" — the mode or the interface could not be read,
/// which is not evidence either way. Callers that reset or reboot on a missing
/// uplink depend on the two staying distinct.
///
/// A free function rather than a [`NetworkManager`] method because the trait
/// has no `#[async_trait]`, and a native `async fn` on it would cost every
/// caller its `&dyn NetworkManager`.
pub async fn station_ip_address(manager: &dyn NetworkManager) -> anyhow::Result<Option<IpAddr>> {
    let data = manager.require_wifi()?.status().await?;
    let configuration = data
        .status
        .configuration
        .ok_or_else(|| anyhow::anyhow!("the enabled WiFi interface has no parsed configuration"))?;
    if configuration.mode != bmc_net_types::wifi::WifiMode::Station {
        // Not "no uplink": the question does not apply to an AP interface, and
        // `status` reads the first *enabled* section, which need not be the
        // station one.
        return Err(anyhow::anyhow!(
            "the enabled WiFi interface is in {:?} mode, not station",
            configuration.mode
        ));
    }
    Ok(data.iface.ip)
}

/// One-line summary of a network reconfiguration for the "applying config" log,
/// shared by the platform managers so both log the same wording.
pub(crate) fn network_config_summary(
    config: Option<&NetworkProtocolConfig>,
    hostname: Option<&str>,
) -> String {
    let cfg = config.map(|c| match c {
        NetworkProtocolConfig::Dhcp => "DHCP".to_owned(),
        NetworkProtocolConfig::Static(s) => {
            // `UNSPECIFIED` is the in-memory "no gateway" marker, not a value
            // the user configured, so it is left out rather than printed.
            let gateway = if s.gateway == std::net::Ipv4Addr::UNSPECIFIED {
                String::new()
            } else {
                format!(" gw {}", s.gateway)
            };
            format!("static IP {} mask {}{gateway}", s.address, s.netmask)
        }
    });
    match (cfg.as_deref(), hostname) {
        (Some(c), Some(h)) => format!("{c}; hostname {h}"),
        (Some(c), None) => c.to_owned(),
        (None, Some(h)) => format!("hostname {h}"),
        (None, None) => "no changes".to_owned(),
    }
}

/// Validates a hostname against RFC 1123: at most 253 characters total,
/// dot-separated labels of 1-63 ASCII alphanumeric/hyphen characters, with
/// no label starting or ending with a hyphen.
///
/// Every [`NetworkManager::set_hostname`] backend calls this before writing
/// anything: the buildroot backend serializes the hostname into the
/// line-oriented `/etc/network.conf` (consumed by the `S38network` shell
/// script), so unvalidated input such as `"deck\ndhcp=true"` would inject
/// arbitrary config lines.
///
/// # Errors
///
/// Returns the first violated rule.
pub fn validate_hostname(hostname: &str) -> Result<(), HostnameError> {
    /// RFC 1123 maximum total hostname length, in bytes.
    const MAX_HOSTNAME_LEN: usize = 253;
    /// RFC 1123 maximum length of a single dot-separated label, in bytes.
    const MAX_LABEL_LEN: usize = 63;

    if hostname.is_empty() {
        return Err(HostnameError::Empty);
    }
    // Ahead of the lengths, which count bytes: a name in another script must
    // hear about its characters, not about a length it did not type.
    if !hostname
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return Err(HostnameError::Character {
            hostname: hostname.to_owned(),
        });
    }
    if hostname.len() > MAX_HOSTNAME_LEN {
        return Err(HostnameError::TooLong {
            max: MAX_HOSTNAME_LEN,
        });
    }
    for label in hostname.split('.') {
        if label.is_empty() {
            return Err(HostnameError::EmptyLabel {
                hostname: hostname.to_owned(),
            });
        }
        if label.len() > MAX_LABEL_LEN {
            return Err(HostnameError::LabelTooLong {
                hostname: hostname.to_owned(),
                max: MAX_LABEL_LEN,
            });
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(HostnameError::HyphenAtLabelEdge {
                hostname: hostname.to_owned(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use bmc_net_types::network::{NetworkProtocolConfig, NetworkProtocolConfigStatic};
    use get_if_addrs::{IfAddr, Ifv4Addr};

    use super::{
        HostnameError, Interface, holds_address, network_config_summary, validate_hostname,
        wired_ipv4,
    };

    #[test]
    fn config_summary_reads_as_the_user_configured_it() {
        let mut config = NetworkProtocolConfigStatic {
            address: Ipv4Addr::new(10, 0, 0, 5),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            gateway: Ipv4Addr::UNSPECIFIED,
            dns_servers: Vec::new(),
        };
        assert_eq!(
            network_config_summary(Some(&NetworkProtocolConfig::Static(config.clone())), None),
            "static IP 10.0.0.5 mask 255.255.255.0"
        );
        config.gateway = Ipv4Addr::new(10, 0, 0, 1);
        assert_eq!(
            network_config_summary(
                Some(&NetworkProtocolConfig::Static(config)),
                Some("miner-01")
            ),
            "static IP 10.0.0.5 mask 255.255.255.0 gw 10.0.0.1; hostname miner-01"
        );
        assert_eq!(
            network_config_summary(Some(&NetworkProtocolConfig::Dhcp), None),
            "DHCP"
        );
    }

    const ETH: &str = "eth0";

    fn v4(name: &str, ip: Ipv4Addr) -> Interface {
        Interface {
            name: name.to_owned(),
            addr: IfAddr::V4(Ifv4Addr {
                ip,
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                broadcast: None,
            }),
        }
    }

    #[test]
    fn a_plugged_in_port_with_a_lease_is_reachable() {
        let ip = Ipv4Addr::new(10, 33, 50, 103);
        assert_eq!(wired_ipv4(&[v4(ETH, ip)], ETH, true), Some(ip));
    }

    #[test]
    fn an_unplugged_port_keeps_no_address_on_screen() {
        let ip = Ipv4Addr::new(10, 33, 50, 103);
        assert_eq!(
            wired_ipv4(&[v4(ETH, ip)], ETH, false),
            None,
            "a static network.lan keeps its address after the cable is pulled"
        );
    }

    #[test]
    fn a_link_local_lease_is_not_a_way_to_reach_the_device() {
        let interfaces = [
            v4(ETH, Ipv4Addr::new(169, 254, 1, 5)),
            v4(ETH, Ipv4Addr::UNSPECIFIED),
            v4("lo", Ipv4Addr::LOCALHOST),
        ];
        assert_eq!(wired_ipv4(&interfaces, ETH, true), None);
    }

    #[test]
    fn a_routable_address_wins_over_a_link_local_one_on_the_same_port() {
        let ip = Ipv4Addr::new(192, 168, 1, 20);
        let interfaces = [v4(ETH, Ipv4Addr::new(169, 254, 1, 5)), v4(ETH, ip)];
        assert_eq!(wired_ipv4(&interfaces, ETH, true), Some(ip));
    }

    #[test]
    fn another_interface_does_not_answer_for_the_port() {
        let interfaces = [v4("wlan0", Ipv4Addr::new(192, 168, 1, 20))];
        assert_eq!(wired_ipv4(&interfaces, ETH, true), None);
    }

    #[test]
    fn the_setup_ap_is_up_while_some_interface_holds_its_address() {
        let ap = Ipv4Addr::new(10, 0, 0, 21);
        let interfaces = [v4(ETH, Ipv4Addr::new(10, 33, 50, 103)), v4("ethap0", ap)];
        assert!(holds_address(&interfaces, ap));
    }

    #[test]
    fn the_setup_ap_is_down_once_its_address_is_unbound() {
        let ap = Ipv4Addr::new(10, 0, 0, 21);
        let interfaces = [
            v4(ETH, Ipv4Addr::new(10, 33, 50, 103)),
            v4("lo", Ipv4Addr::LOCALHOST),
        ];
        assert!(!holds_address(&interfaces, ap));
        assert!(!holds_address(&[], ap));
    }

    #[test]
    fn valid_hostnames_accepted() {
        assert!(validate_hostname("Antminer").is_ok());
        assert!(validate_hostname("miner-01.example.com").is_ok());
    }

    #[test]
    fn newline_injection_rejected() {
        assert!(matches!(
            validate_hostname("deck\ndhcp=true"),
            Err(HostnameError::Character { .. })
        ));
    }

    #[test]
    fn malformed_hostnames_rejected_by_the_rule_they_break() {
        let valid_254_bytes = format!("{}ab", "abc.".repeat(63));
        assert_eq!(valid_254_bytes.len(), 254, "BUG: the name is one byte over");

        assert_eq!(validate_hostname(""), Err(HostnameError::Empty));
        assert_eq!(
            validate_hostname(&valid_254_bytes),
            Err(HostnameError::TooLong { max: 253 })
        );
        for hostname in ["miner..lan", ".miner", "miner."] {
            assert!(
                matches!(
                    validate_hostname(hostname),
                    Err(HostnameError::EmptyLabel { .. })
                ),
                "{hostname:?}"
            );
        }
        assert!(matches!(
            validate_hostname(&"a".repeat(64)),
            Err(HostnameError::LabelTooLong { max: 63, .. })
        ));
        assert!(matches!(
            validate_hostname("host name"),
            Err(HostnameError::Character { .. })
        ));
        assert!(matches!(
            validate_hostname("-miner"),
            Err(HostnameError::HyphenAtLabelEdge { .. })
        ));
    }

    #[test]
    fn a_name_in_another_script_breaks_the_character_rule_not_a_length() {
        for hostname in ["设备".repeat(85), "一".repeat(22)] {
            assert!(
                matches!(
                    validate_hostname(&hostname),
                    Err(HostnameError::Character { .. })
                ),
                "{hostname:?}"
            );
        }
    }
}
