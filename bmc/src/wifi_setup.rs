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

//! Wi-Fi setup from the device's own screen, over `deck_wifi_setup_v1`:
//! scans answered with ids, and joins started by id or by name through the setup's own join,
//! so they share its progress feed and its one-join-at-a-time rule.

use std::collections::BTreeMap;
use std::sync::Arc;

use bmc_net_types::wifi::{EncryptionType, SignalStrength, WifiScanItem};
use bmc_upgrade::firmware::FirmwareIndex;
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{info, warn};

use crate::BmcManager;
use crate::compositor::{
    Compositor, WifiConnectDecline, WifiJoinAnswer, WifiJoinId, WifiScanAnswer, WifiScanEntry,
    WifiSetupCommand,
};
use crate::initial_setup::{InitialSetup, WifiSetupError};
use crate::manager::{BmcState, WifiNetworkConfig};

/// A network is a name broadcast with one encryption,
/// the unit the scan lists and a join needs.
type Network = (String, EncryptionType);

/// An id per network, handed out the first time a scan finds it
/// and kept for as long as bmc runs, so an id on screen survives a rescan.
#[derive(Debug, Default)]
struct NetworkIds {
    ids: BTreeMap<Network, u32>,
    /// Indexed by id.
    networks: Vec<Network>,
}

impl NetworkIds {
    /// `None` once the ids run out.
    fn id(&mut self, ssid: &str, encryption: EncryptionType) -> Option<u32> {
        let network = (ssid.to_owned(), encryption);
        if let Some(id) = self.ids.get(&network) {
            return Some(*id);
        }
        let id = u32::try_from(self.networks.len()).ok()?;
        self.networks.push(network.clone());
        self.ids.insert(network, id);
        Some(id)
    }

    fn network(&self, id: u32) -> Option<&Network> {
        self.networks.get(usize::try_from(id).ok()?)
    }

    /// A scan as the overlay is told it.
    fn entries(&mut self, scan: Vec<WifiScanItem>) -> Vec<WifiScanEntry> {
        scan.into_iter()
            .filter(is_heard)
            .filter_map(|item| {
                let Some(id) = self.id(&item.ssid, item.encryption_type) else {
                    warn!("No Wi-Fi network id left for {:?}", item.ssid);
                    return None;
                };
                Some(WifiScanEntry {
                    id,
                    secured: item.encryption_type != EncryptionType::None,
                    signal_dbm: item.signal_level,
                    ssid: item.ssid,
                })
            })
            .collect()
    }

    /// The join a connect asks for and the setup it belongs to, or why it cannot start.
    fn join(
        &self,
        state: BmcState,
        id: u32,
        password: Option<String>,
    ) -> Result<(WifiNetworkConfig, SetupJoin), WifiConnectDecline> {
        let setup = setup_join(state).ok_or(WifiConnectDecline::NotInSetup)?;
        let (ssid, encryption) = self.network(id).ok_or(WifiConnectDecline::UnknownNetwork)?;
        let config = WifiNetworkConfig {
            ssid: ssid.clone(),
            password: password_for(*encryption, password)?,
            encryption: *encryption,
        };
        Ok((config, setup))
    }
}

/// As [`NetworkIds::join`], for a network named rather than scanned.
fn join_hidden(
    state: BmcState,
    ssid: String,
    encryption: EncryptionType,
    password: Option<String>,
) -> Result<(WifiNetworkConfig, SetupJoin), WifiConnectDecline> {
    let setup = setup_join(state).ok_or(WifiConnectDecline::NotInSetup)?;
    if is_blank_name(&ssid) {
        return Err(WifiConnectDecline::MissingName);
    }
    let config = WifiNetworkConfig {
        ssid,
        password: password_for(encryption, password)?,
        encryption,
    };
    Ok((config, setup))
}

/// Only the password's presence is checked: a wrong key fails the join itself,
/// as the driver judges it, rather than against a second copy of its rules.
fn password_for(
    encryption: EncryptionType,
    password: Option<String>,
) -> Result<Option<String>, WifiConnectDecline> {
    if encryption == EncryptionType::None {
        return Ok(None);
    }
    let given = password.filter(|password| !password.is_empty());
    given.map(Some).ok_or(WifiConnectDecline::MissingPassword)
}

/// The setup a Wi-Fi join belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetupJoin {
    First,
    /// A set-up device joining another network.
    Reconfiguration,
}

/// The setup a join in `state` belongs to, or `None` outside the Wi-Fi setup,
/// where neither the screen nor the web wizard may scan or join.
pub(crate) fn setup_join(state: BmcState) -> Option<SetupJoin> {
    match state {
        BmcState::FactoryDefault => Some(SetupJoin::First),
        BmcState::WifiReconfiguration => Some(SetupJoin::Reconfiguration),
        BmcState::SetupPending | BmcState::Operational | BmcState::Unsupported => None,
    }
}

/// Whether a scanned network is still heard.
/// One with no signal is one the radio has lost, and neither setup lists it.
pub(crate) fn is_heard(item: &WifiScanItem) -> bool {
    item.signal_strength() != SignalStrength::Offline
}

/// Whether `ssid` names no network, which neither setup tries to join.
pub(crate) fn is_blank_name(ssid: &str) -> bool {
    ssid.trim().is_empty()
}

/// Serve the overlay's Wi-Fi setup commands.
pub(crate) fn spawn_wifi_setup_handler<T, F>(
    compositor: Arc<dyn Compositor>,
    manager: Arc<T>,
    initial_setup: InitialSetup<T, F>,
) where
    T: BmcManager,
    F: FirmwareIndex,
{
    let commands = compositor.wifi_setup_receiver();
    let state = {
        let manager = manager.clone();
        move || {
            let manager = manager.clone();
            async move {
                manager
                    .network_manager()
                    .provisioning()
                    .device_state()
                    .await
            }
        }
    };
    let scan = move || {
        let manager = manager.clone();
        async move {
            if let Some(wifi) = manager.network_manager().wifi() {
                wifi.scan().await
            } else {
                Err(anyhow::anyhow!("the device has no Wi-Fi"))
            }
        }
    };
    let join = move |config, setup| initial_setup.connect_to_wifi(config, setup);
    tokio::spawn(async move {
        serve(commands, state, scan, join, &*compositor).await;
    });
}

/// Answer each command in turn, reading the device state afresh for every one.
async fn serve<St, Sc>(
    mut commands: UnboundedReceiver<WifiSetupCommand>,
    state: impl Fn() -> St,
    scan: impl Fn() -> Sc,
    join: impl Fn(WifiNetworkConfig, SetupJoin) -> Result<(), WifiSetupError>,
    compositor: &dyn Compositor,
) where
    St: Future<Output = BmcState>,
    Sc: Future<Output = anyhow::Result<Vec<WifiScanItem>>>,
{
    let mut ids = NetworkIds::default();
    while let Some(command) = commands.recv().await {
        match command {
            WifiSetupCommand::Scan => {
                answer_scan(&mut ids, state().await, scan(), compositor).await;
            }
            WifiSetupCommand::Connect {
                join: reply_to,
                id,
                password,
            } => {
                let state = state().await;
                let asked = ids.join(state, id, password);
                answer_connect(reply_to, asked, state, &join, compositor);
            }
            WifiSetupCommand::ConnectHidden {
                join: reply_to,
                ssid,
                encryption,
                password,
            } => {
                let state = state().await;
                let asked = join_hidden(state, ssid, encryption, password);
                answer_connect(reply_to, asked, state, &join, compositor);
            }
        }
    }
}

/// Await `scan` in the Wi-Fi setup only.
/// A scan refused or failed is answered too, as failed rather than empty,
/// so the overlay's wait for it ends and its list stands.
async fn answer_scan(
    ids: &mut NetworkIds,
    state: BmcState,
    scan: impl Future<Output = anyhow::Result<Vec<WifiScanItem>>>,
    compositor: &dyn Compositor,
) {
    let answer = if setup_join(state).is_some() {
        match scan.await {
            Ok(scan) => WifiScanAnswer::Found(ids.entries(scan)),
            Err(e) => {
                warn!("Wi-Fi setup scan failed: {e:#}");
                WifiScanAnswer::Failed
            }
        }
    } else {
        info!(%state, "Wi-Fi setup scan refused");
        WifiScanAnswer::Failed
    };
    if let Err(e) = compositor.broadcast_wifi_scan(answer) {
        warn!("broadcast_wifi_scan failed: {e}");
    }
}

/// Start the join a connect asked for through `join`,
/// and tell the overlay's join `reply_to` whether it started.
fn answer_connect(
    reply_to: WifiJoinId,
    asked: Result<(WifiNetworkConfig, SetupJoin), WifiConnectDecline>,
    state: BmcState,
    join: impl FnOnce(WifiNetworkConfig, SetupJoin) -> Result<(), WifiSetupError>,
    compositor: &dyn Compositor,
) {
    let started = asked.and_then(|(config, setup)| {
        join(config, setup).map_err(|WifiSetupError::InProgress| WifiConnectDecline::Busy)
    });
    let answer = match started {
        Ok(()) => WifiJoinAnswer::Started,
        Err(reason) => {
            info!(?reason, %state, "Wi-Fi setup join declined");
            WifiJoinAnswer::Declined(reason)
        }
    };
    if let Err(e) = compositor.answer_wifi_join(reply_to, answer) {
        warn!("answer_wifi_join failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    use super::*;
    use crate::compositor::testing::RecordingCompositor;

    fn answers(compositor: &RecordingCompositor) -> Vec<(WifiJoinId, WifiJoinAnswer)> {
        compositor
            .wifi_join_answers
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone()
    }

    fn scans(compositor: &RecordingCompositor) -> Vec<WifiScanAnswer> {
        compositor
            .wifi_scans
            .lock()
            .expect("BUG: recording compositor lock must not be poisoned")
            .clone()
    }

    #[tokio::test]
    async fn a_connect_joins_by_the_id_an_earlier_scan_handed_out() {
        let compositor = RecordingCompositor::default();
        let joined = RefCell::new(Vec::new());
        let (commands, received) = tokio::sync::mpsc::unbounded_channel();
        let overlay = async {
            commands
                .send(WifiSetupCommand::Scan)
                .expect("BUG: serve holds the receiver until the sender drops");
            let id = loop {
                if let Some(WifiScanAnswer::Found(entries)) = scans(&compositor).first()
                    && let Some(entry) = entries.first()
                {
                    break entry.id;
                }
                tokio::task::yield_now().await;
            };
            commands
                .send(WifiSetupCommand::Connect {
                    join: WifiJoinId(1),
                    id,
                    password: Some("pass".to_owned()),
                })
                .expect("BUG: serve holds the receiver until the sender drops");
            drop(commands);
        };
        let served = async {
            tokio::join!(
                serve(
                    received,
                    async || BmcState::FactoryDefault,
                    async || Ok(vec![item("Home", -50, EncryptionType::Wpa2)]),
                    |config: WifiNetworkConfig, _| {
                        joined.borrow_mut().push(config.ssid);
                        Ok(())
                    },
                    &compositor,
                ),
                overlay,
            );
        };
        tokio::time::timeout(Duration::from_secs(5), served)
            .await
            .expect("BUG: serve answers the scan with what it found and ends once commands stop");
        assert_eq!(joined.into_inner(), ["Home"]);
    }

    #[tokio::test]
    async fn a_failed_scan_is_answered_as_failed_not_as_empty() {
        let compositor = RecordingCompositor::default();
        answer_scan(
            &mut NetworkIds::default(),
            BmcState::FactoryDefault,
            async { Err(anyhow::anyhow!("radio busy")) },
            &compositor,
        )
        .await;
        assert_eq!(scans(&compositor), [WifiScanAnswer::Failed]);
    }

    #[tokio::test]
    async fn a_scan_in_the_wifi_setup_is_answered_with_what_it_found() {
        let compositor = RecordingCompositor::default();
        answer_scan(
            &mut NetworkIds::default(),
            BmcState::FactoryDefault,
            async { Ok(vec![item("Home", -50, EncryptionType::Wpa2)]) },
            &compositor,
        )
        .await;
        let names: Vec<Option<Vec<String>>> = scans(&compositor)
            .into_iter()
            .map(|answer| match answer {
                WifiScanAnswer::Found(entries) => {
                    Some(entries.into_iter().map(|entry| entry.ssid).collect())
                }
                WifiScanAnswer::Failed => None,
            })
            .collect();
        assert_eq!(names, [Some(vec!["Home".to_owned()])]);
    }

    #[tokio::test]
    async fn outside_the_wifi_setup_a_scan_is_answered_without_scanning() {
        for state in [
            BmcState::SetupPending,
            BmcState::Operational,
            BmcState::Unsupported,
        ] {
            let compositor = RecordingCompositor::default();
            answer_scan(
                &mut NetworkIds::default(),
                state,
                async { panic!("scanned in {state}") },
                &compositor,
            )
            .await;
            assert_eq!(scans(&compositor), [WifiScanAnswer::Failed], "{state}");
        }
    }

    #[test]
    fn a_join_already_under_way_declines_the_connect_as_busy() {
        let compositor = RecordingCompositor::default();
        let mut ids = NetworkIds::default();
        let id = ids
            .id("Cafe", EncryptionType::None)
            .expect("BUG: a new table has ids left");
        answer_connect(
            WifiJoinId(1),
            ids.join(BmcState::FactoryDefault, id, None),
            BmcState::FactoryDefault,
            |_, _| Err(WifiSetupError::InProgress),
            &compositor,
        );
        assert_eq!(
            answers(&compositor),
            [(
                WifiJoinId(1),
                WifiJoinAnswer::Declined(WifiConnectDecline::Busy)
            )]
        );
    }

    #[tokio::test]
    async fn each_join_is_answered_under_its_own_id() {
        let compositor = RecordingCompositor::default();
        let started = Cell::new(false);
        let (commands, received) = tokio::sync::mpsc::unbounded_channel();
        for join in [WifiJoinId(1), WifiJoinId(2)] {
            commands
                .send(WifiSetupCommand::ConnectHidden {
                    join,
                    ssid: "Hidden".to_owned(),
                    encryption: EncryptionType::None,
                    password: None,
                })
                .expect("BUG: the receiver is held until serve ends");
        }
        drop(commands);
        serve(
            received,
            async || BmcState::FactoryDefault,
            async || panic!("a hidden network is joined without a scan"),
            |_, _| {
                if started.replace(true) {
                    Err(WifiSetupError::InProgress)
                } else {
                    Ok(())
                }
            },
            &compositor,
        )
        .await;
        assert_eq!(
            answers(&compositor),
            [
                (WifiJoinId(1), WifiJoinAnswer::Started),
                (
                    WifiJoinId(2),
                    WifiJoinAnswer::Declined(WifiConnectDecline::Busy)
                ),
            ]
        );
    }

    #[test]
    fn a_refused_connect_never_starts_a_join() {
        let mut ids = NetworkIds::default();
        let secured = ids
            .id("Home", EncryptionType::Wpa2)
            .expect("BUG: a new table has ids left");
        let never_handed_out = secured + 1;
        for (state, id, password, reason) in [
            (
                BmcState::FactoryDefault,
                never_handed_out,
                None,
                WifiConnectDecline::UnknownNetwork,
            ),
            (
                BmcState::Operational,
                secured,
                Some("pass".to_owned()),
                WifiConnectDecline::NotInSetup,
            ),
            (
                BmcState::FactoryDefault,
                secured,
                None,
                WifiConnectDecline::MissingPassword,
            ),
        ] {
            let compositor = RecordingCompositor::default();
            answer_connect(
                WifiJoinId(1),
                ids.join(state, id, password),
                state,
                |_, _| panic!("started a join refused as {reason:?}"),
                &compositor,
            );
            assert_eq!(
                answers(&compositor),
                [(WifiJoinId(1), WifiJoinAnswer::Declined(reason))]
            );
        }
    }

    #[test]
    fn a_started_join_is_answered_as_started() {
        let compositor = RecordingCompositor::default();
        let mut ids = NetworkIds::default();
        let id = ids
            .id("Home", EncryptionType::Wpa2)
            .expect("BUG: a new table has ids left");
        let joined = RefCell::new(None);
        answer_connect(
            WifiJoinId(1),
            ids.join(BmcState::WifiReconfiguration, id, Some("pass".to_owned())),
            BmcState::WifiReconfiguration,
            |config: WifiNetworkConfig, setup| {
                joined.replace(Some((config.ssid, setup)));
                Ok(())
            },
            &compositor,
        );
        assert_eq!(
            joined.into_inner(),
            Some(("Home".to_owned(), SetupJoin::Reconfiguration))
        );
        assert_eq!(
            answers(&compositor),
            [(WifiJoinId(1), WifiJoinAnswer::Started)]
        );
    }

    fn item(ssid: &str, signal_level: i32, encryption_type: EncryptionType) -> WifiScanItem {
        WifiScanItem::new(ssid.to_owned(), signal_level, encryption_type)
    }

    #[test]
    fn a_network_keeps_its_id_on_a_later_scan() {
        let mut ids = NetworkIds::default();
        let first = ids.entries(vec![
            item("Cafe", -60, EncryptionType::None),
            item("Home", -50, EncryptionType::Wpa2),
        ]);
        let later = ids.entries(vec![item("Home", -70, EncryptionType::Wpa2)]);
        assert_eq!(later[0].id, first[1].id);
    }

    #[test]
    fn one_name_with_two_encryptions_is_two_networks() {
        let mut ids = NetworkIds::default();
        let entries = ids.entries(vec![
            item("Home", -50, EncryptionType::Wpa2),
            item("Home", -55, EncryptionType::Wpa2_3),
        ]);
        assert_ne!(entries[0].id, entries[1].id);
    }

    #[test]
    fn an_entry_with_no_signal_is_left_out() {
        let mut ids = NetworkIds::default();
        let entries = ids.entries(vec![
            item("Lost", 0, EncryptionType::Wpa2),
            item("Home", -50, EncryptionType::Wpa2),
        ]);
        let names: Vec<_> = entries.iter().map(|entry| entry.ssid.as_str()).collect();
        assert_eq!(names, ["Home"]);
    }

    #[test]
    fn a_name_holding_a_nul_joins_by_that_name() {
        let mut ids = NetworkIds::default();
        let entries = ids.entries(vec![item("Home\0Guest", -50, EncryptionType::Wpa2)]);
        let [entry] = entries.as_slice() else {
            panic!("BUG: the network is listed, got {entries:?}");
        };
        let (config, _) = ids
            .join(BmcState::FactoryDefault, entry.id, Some("pass".to_owned()))
            .expect("BUG: a factory-default device joins a scanned network");
        assert_eq!(config.ssid, "Home\0Guest");
    }

    #[test]
    fn only_an_open_network_reads_as_unsecured() {
        let mut ids = NetworkIds::default();
        let entries = ids.entries(vec![
            item("Cafe", -60, EncryptionType::None),
            item("Old", -60, EncryptionType::Wep),
        ]);
        let secured: Vec<_> = entries.iter().map(|entry| entry.secured).collect();
        assert_eq!(secured, [false, true]);
    }

    #[test]
    fn a_connect_joins_the_entry_its_id_named_with_its_encryption() {
        let mut ids = NetworkIds::default();
        let entries = ids.entries(vec![
            item("Home", -50, EncryptionType::Wpa2),
            item("Home", -55, EncryptionType::Wpa2_3),
        ]);
        let (config, setup) = ids
            .join(
                BmcState::FactoryDefault,
                entries[1].id,
                Some("pass".to_owned()),
            )
            .expect("BUG: a factory-default device joins a scanned network");
        assert_eq!(
            (
                config.ssid.as_str(),
                config.encryption,
                config.password.as_deref(),
                setup
            ),
            (
                "Home",
                EncryptionType::Wpa2_3,
                Some("pass"),
                SetupJoin::First
            )
        );
    }

    #[test]
    fn a_secured_network_given_no_password_is_declined() {
        let mut ids = NetworkIds::default();
        let id = ids
            .id("Home", EncryptionType::Wpa2)
            .expect("BUG: a new table has ids left");
        for password in [None, Some(String::new())] {
            assert_eq!(
                ids.join(BmcState::FactoryDefault, id, password.clone())
                    .map(|_| ()),
                Err(WifiConnectDecline::MissingPassword),
                "{password:?}"
            );
        }
    }

    #[test]
    fn an_open_network_drops_a_password_it_was_given() {
        let mut ids = NetworkIds::default();
        let id = ids
            .id("Cafe", EncryptionType::None)
            .expect("BUG: a new table has ids left");
        let (config, _) = ids
            .join(BmcState::FactoryDefault, id, Some("stray".to_owned()))
            .expect("BUG: an open network joins whatever it was given");
        assert_eq!(config.password, None);
    }

    #[test]
    fn a_connect_while_reconfiguring_reconfigures() {
        let mut ids = NetworkIds::default();
        let id = ids
            .id("Cafe", EncryptionType::None)
            .expect("BUG: a new table has ids left");
        let (_, setup) = ids
            .join(BmcState::WifiReconfiguration, id, None)
            .expect("BUG: a reconfiguring device joins a scanned network");
        assert_eq!(setup, SetupJoin::Reconfiguration);
    }

    #[test]
    fn a_connect_outside_the_wifi_setup_is_declined() {
        let mut ids = NetworkIds::default();
        let id = ids
            .id("Home", EncryptionType::Wpa2)
            .expect("BUG: a new table has ids left");
        for state in [
            BmcState::SetupPending,
            BmcState::Operational,
            BmcState::Unsupported,
        ] {
            assert_eq!(
                ids.join(state, id, None).map(|_| ()),
                Err(WifiConnectDecline::NotInSetup),
                "{state}"
            );
        }
    }

    #[test]
    fn a_connect_to_an_id_never_handed_out_is_declined() {
        let ids = NetworkIds::default();
        assert_eq!(
            ids.join(BmcState::FactoryDefault, 0, None).map(|_| ()),
            Err(WifiConnectDecline::UnknownNetwork)
        );
    }

    #[tokio::test]
    async fn a_hidden_connect_joins_the_network_it_names_unscanned() {
        let compositor = RecordingCompositor::default();
        let joined = RefCell::new(Vec::new());
        let (commands, received) = tokio::sync::mpsc::unbounded_channel();
        commands
            .send(WifiSetupCommand::ConnectHidden {
                join: WifiJoinId(1),
                ssid: "Hidden".to_owned(),
                encryption: EncryptionType::Wpa2_3,
                password: Some("pass".to_owned()),
            })
            .expect("BUG: the receiver is held until serve ends");
        drop(commands);
        serve(
            received,
            async || BmcState::WifiReconfiguration,
            async || panic!("a hidden network is joined without a scan"),
            |config: WifiNetworkConfig, setup| {
                joined
                    .borrow_mut()
                    .push((config.ssid, config.encryption, config.password, setup));
                Ok(())
            },
            &compositor,
        )
        .await;
        assert_eq!(
            joined.into_inner(),
            [(
                "Hidden".to_owned(),
                EncryptionType::Wpa2_3,
                Some("pass".to_owned()),
                SetupJoin::Reconfiguration
            )]
        );
        assert_eq!(
            answers(&compositor),
            [(WifiJoinId(1), WifiJoinAnswer::Started)]
        );
    }

    #[test]
    fn a_refused_hidden_connect_says_why() {
        for (state, ssid, password, reason) in [
            (
                BmcState::FactoryDefault,
                " ",
                Some("pass"),
                WifiConnectDecline::MissingName,
            ),
            (
                BmcState::Operational,
                "Hidden",
                Some("pass"),
                WifiConnectDecline::NotInSetup,
            ),
            (
                BmcState::FactoryDefault,
                "Hidden",
                Some(""),
                WifiConnectDecline::MissingPassword,
            ),
        ] {
            assert_eq!(
                join_hidden(
                    state,
                    ssid.to_owned(),
                    EncryptionType::Wpa2,
                    password.map(str::to_owned)
                )
                .map(|_| ()),
                Err(reason),
                "{state} {ssid:?}"
            );
        }
    }

    #[test]
    fn an_open_hidden_network_drops_a_password_it_was_given() {
        let (config, _) = join_hidden(
            BmcState::FactoryDefault,
            "Hidden".to_owned(),
            EncryptionType::None,
            Some("stray".to_owned()),
        )
        .expect("BUG: an open hidden network joins whatever it was given");
        assert_eq!(config.password, None);
    }
}
