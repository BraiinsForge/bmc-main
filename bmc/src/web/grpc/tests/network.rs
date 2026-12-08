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

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use bmc_grpc::web::{
    EncryptionType, NetworkConfig, NetworkConfigStatic, NetworkService as _, SetWifiRequest,
    SignalStrength, network_config::Protocol,
};
use bmc_intl::Language;
use bmc_net::mock::MockNetworkManager;
use bmc_net_types::wifi::{
    EncryptionType as WifiEncryption, WifiConfiguration, WifiJoinError, WifiLinkState, WifiMode,
    WifiStatus,
};
use buffa::EnumValue;
use buffa_types::google::protobuf::Empty;
use connectrpc::{ErrorCode, ServiceResult};
use futures::FutureExt as _;
use strum::IntoEnumIterator as _;
use tokio::sync::{Notify, watch};

use super::boser_managed::StubBmcManager;
use super::{
    assert_worded, field_violations, no_session, reasons, status_text, the_reason,
    violation_fields, wire_request,
};
use crate::initial_setup::{InitSetupState, StateService, Uplink, WifiJoins, WifiSetupError};
use crate::web::grpc::network::{
    NetworkService, WifiJoinFailure, failed_wifi_status, into_grpc_wifi_status,
    parse_network_config, try_into_encryption_type, try_into_wifi_network_config,
};
use crate::web::grpc::shared::ToStatus as _;

/// How long a test waits for a step on the feed; only a step that never comes reaches it.
const STEP_TIMEOUT: Duration = Duration::from_secs(5);

#[test]
fn every_refused_network_field_is_worded() {
    let no_protocol = NetworkConfig::default();
    let bad_address = NetworkConfig {
        protocol: Some(Protocol::Static(NetworkConfigStatic {
            address: String::new(),
            netmask: "999".to_owned(),
            gateway: "0.0.0.0".to_owned(),
            dns_servers: vec![],
        })),
    };
    assert_worded(|intl| {
        let refused = |config| {
            parse_network_config(intl, config, "protocol", "")
                .expect_err("BUG: the config is refused")
        };
        let no_encryption = try_into_encryption_type(intl, EncryptionType::Unspecified.into())
            .expect_err("BUG: nothing is chosen");
        let mut refusals = vec![
            the_reason(refused(&no_protocol)),
            the_reason(field_violations(&no_encryption)),
        ];
        refusals.extend(reasons::<2>(refused(&bad_address)));
        let nul = try_into_wifi_network_config(intl, wifi_holding_a_nul())
            .expect_err("BUG: a NUL is refused");
        refusals.extend(reasons::<2>(field_violations(&nul)));
        refusals
    });
}

/// A join request whose name and password each hold a NUL.
fn wifi_holding_a_nul() -> SetWifiRequest {
    SetWifiRequest {
        ssid: "Home\0Net".to_owned(),
        password: Some("se\0cret".to_owned()),
        encryption_type: EncryptionType::Wpa2.into(),
    }
}

#[test]
fn a_nul_in_the_name_or_the_password_is_refused_on_its_field() {
    let intl = bmc_intl::shared_formatter(Language::EN);
    let error = try_into_wifi_network_config(&intl, wifi_holding_a_nul())
        .expect_err("a NUL cannot reach the network setup");
    assert_eq!(error.code, ErrorCode::InvalidArgument);
    assert_eq!(violation_fields(&error), ["ssid", "password"]);
}

#[test]
fn every_wifi_status_is_worded() {
    assert_worded(|intl| {
        let join = |error: anyhow::Error| status_text(&WifiJoinFailure(error).to_status(intl));
        vec![
            status_text(&failed_wifi_status(intl)),
            status_text(&WifiSetupError::InProgress.to_status(intl)),
            join(WifiJoinError::WrongKey("1".to_owned()).into()),
            join(WifiJoinError::NetworkNotFound("1".to_owned()).into()),
            join(anyhow::anyhow!("1")),
        ]
    });
}

fn service(network: MockNetworkManager, progress: &StateService) -> NetworkService<StubBmcManager> {
    let manager = Arc::new(StubBmcManager::with_network(network));
    let wifi_joins = WifiJoins::new(
        manager.clone(),
        Arc::new(AtomicBool::new(false)),
        progress.clone(),
    );
    NetworkService::new(manager, wifi_joins)
}

async fn join_home_net(service: &NetworkService<StubBmcManager>) -> ServiceResult<Empty> {
    wire_request!(
        request,
        SetWifiRequest {
            ssid: "HomeNet".to_owned(),
            password: Some("secret".to_owned()),
            encryption_type: EncryptionType::Wpa2.into(),
        }
    );
    service.set_wifi(no_session(), request).await
}

async fn wait_for_step(feed: &mut watch::Receiver<Option<InitSetupState>>, step: &InitSetupState) {
    tokio::time::timeout(
        STEP_TIMEOUT,
        feed.wait_for(|seen| seen.as_ref() == Some(step)),
    )
    .await
    .unwrap_or_else(|_| panic!("the feed never reported {step:?}"))
    .expect("BUG: the feed's sender lives in the test");
}

#[tokio::test]
async fn a_web_ui_join_names_the_network_before_joining() {
    let gate = Arc::new(Notify::new());
    let progress = StateService::new();
    let mut feed = progress.subscribe();
    let service = service(
        MockNetworkManager::default().with_join_gate(gate.clone()),
        &progress,
    );
    let call = tokio::spawn(async move { join_home_net(&service).await });

    wait_for_step(
        &mut feed,
        &InitSetupState::SwitchingUplink {
            uplink: Uplink::Wifi {
                ssid: "HomeNet".to_owned(),
            },
        },
    )
    .await;
    gate.notify_one();

    assert!(
        call.await.expect("BUG: the call does not panic").is_ok(),
        "the join succeeds"
    );
    assert_eq!(*feed.borrow(), Some(InitSetupState::WifiConnectionSuccess));
}

#[tokio::test]
async fn a_failed_web_ui_join_reports_the_failure_and_errors() {
    let progress = StateService::new();
    let feed = progress.subscribe();
    let service = service(MockNetworkManager::default().with_failing_join(), &progress);

    let error = join_home_net(&service)
        .await
        .expect_err("the mock join fails");

    assert_eq!(error.code, ErrorCode::Internal);
    assert_eq!(*feed.borrow(), Some(InitSetupState::WifiConnectionFailed));
}

#[tokio::test]
async fn a_join_outlives_a_client_that_hangs_up() {
    let gate = Arc::new(Notify::new());
    let progress = StateService::new();
    let mut feed = progress.subscribe();
    let service = service(
        MockNetworkManager::default().with_join_gate(gate.clone()),
        &progress,
    );

    assert!(
        join_home_net(&service).now_or_never().is_none(),
        "the join waits on the gate, so the call is dropped mid-join"
    );
    gate.notify_one();

    wait_for_step(&mut feed, &InitSetupState::WifiConnectionSuccess).await;
}

#[tokio::test]
async fn a_second_join_is_refused_until_the_first_ends() {
    let gate = Arc::new(Notify::new());
    let progress = StateService::new();
    let mut feed = progress.subscribe();
    let service = Arc::new(service(
        MockNetworkManager::default().with_join_gate(gate.clone()),
        &progress,
    ));
    let first = tokio::spawn({
        let service = service.clone();
        async move { join_home_net(&service).await }
    });
    wait_for_step(
        &mut feed,
        &InitSetupState::SwitchingUplink {
            uplink: Uplink::Wifi {
                ssid: "HomeNet".to_owned(),
            },
        },
    )
    .await;

    let error = join_home_net(&service)
        .now_or_never()
        .expect("a refused join answers without waiting on the radio")
        .expect_err("the first join still holds the guard");
    assert_eq!(error.code, ErrorCode::FailedPrecondition);

    gate.notify_one();
    assert!(
        first.await.expect("BUG: the call does not panic").is_ok(),
        "the refused join leaves the first one alone"
    );
    gate.notify_one();
    assert!(
        join_home_net(&service).await.is_ok(),
        "the first join released the guard"
    );
}

fn join_message(error: anyhow::Error) -> Option<String> {
    WifiJoinFailure(error)
        .to_status(&bmc_intl::shared_formatter(Language::EN))
        .message
}

#[test]
fn a_refused_join_tells_the_users_part_from_the_devices() {
    let code = |error: anyhow::Error| {
        WifiJoinFailure(error)
            .to_status(&bmc_intl::shared_formatter(Language::EN))
            .code
    };
    assert_eq!(
        code(WifiJoinError::WrongKey("HomeNet".to_owned()).into()),
        ErrorCode::InvalidArgument,
        "another password may work"
    );
    assert_eq!(
        code(WifiJoinError::NetworkNotFound("HomeNet".to_owned()).into()),
        ErrorCode::FailedPrecondition,
        "the network may come back in range"
    );
    assert_eq!(
        code(anyhow::anyhow!("driver crashed")),
        ErrorCode::Internal,
        "nothing the user typed explains it"
    );
}

#[test]
fn a_rejected_password_names_the_network() {
    assert_eq!(
        join_message(WifiJoinError::WrongKey("HomeNet".to_owned()).into()).as_deref(),
        Some("The password for HomeNet was rejected.")
    );
}

#[test]
fn a_missing_network_is_named() {
    assert_eq!(
        join_message(WifiJoinError::NetworkNotFound("HomeNet".to_owned()).into()).as_deref(),
        Some("No Wi-Fi network named HomeNet was found.")
    );
}

#[test]
fn a_reason_wrapped_in_context_still_names_the_network() {
    let wrapped =
        anyhow::Error::from(WifiJoinError::WrongKey("HomeNet".to_owned())).context("joining");
    assert_eq!(
        join_message(wrapped).as_deref(),
        Some("The password for HomeNet was rejected.")
    );
}

#[test]
fn a_join_failing_for_another_reason_keeps_its_cause_out_of_the_answer() {
    assert_eq!(
        join_message(anyhow::anyhow!("wpa_cli exited with 3")).as_deref(),
        Some("Failed to join the Wi-Fi network!")
    );
}

#[tokio::test]
async fn a_failed_join_releases_the_guard() {
    let progress = StateService::new();
    let service = service(MockNetworkManager::default().with_failing_join(), &progress);

    let _ = join_home_net(&service).await;

    let error = join_home_net(&service)
        .await
        .expect_err("the mock join fails");
    assert_eq!(
        error.code,
        ErrorCode::Internal,
        "the second join ran instead of being refused"
    );
}

#[test]
fn a_saved_network_reports_the_encryption_type_a_join_sends_back() {
    for saved in WifiEncryption::iter() {
        let status = into_grpc_wifi_status(WifiStatus {
            enabled: true,
            configuration: Some(WifiConfiguration {
                mode: WifiMode::Station,
                ssid: "HomeNet".to_owned(),
                encryption_type: saved,
            }),
            sta_link_state: None,
        });
        let reported = status
            .network
            .into_option()
            .expect("BUG: a saved network is reported with its network")
            .encryption_type;
        assert_eq!(
            try_into_encryption_type(&bmc_intl::shared_formatter(Language::EN), reported).ok(),
            Some(saved),
            "{saved} must come back as itself"
        );
    }
}

#[test]
fn a_status_without_a_configuration_reports_no_network() {
    let status = into_grpc_wifi_status(WifiStatus {
        enabled: false,
        configuration: None,
        sta_link_state: None,
    });
    assert!(
        status.network.into_option().is_none(),
        "an unconfigured status must not invent an open network"
    );
}

#[test]
fn a_saved_network_reports_its_signal_as_a_strength_not_a_level() {
    let reported_with = |sta_link_state| {
        into_grpc_wifi_status(WifiStatus {
            enabled: true,
            configuration: Some(WifiConfiguration {
                mode: WifiMode::Station,
                ssid: "HomeNet".to_owned(),
                encryption_type: WifiEncryption::Wpa2,
            }),
            sta_link_state,
        })
        .network
        .into_option()
        .expect("BUG: a saved network is reported with its network")
        .signal_strength
    };

    assert_eq!(
        reported_with(None),
        EnumValue::Known(SignalStrength::Unspecified),
        "a saved network without a link has no strength to report"
    );
    for (level_dbm, strength) in [
        (-34, SignalStrength::Strong),
        (-67, SignalStrength::Moderate),
        (-90, SignalStrength::Weak),
    ] {
        assert_eq!(
            reported_with(Some(WifiLinkState::new("HomeNet", level_dbm))),
            EnumValue::Known(strength),
            "{level_dbm} dBm is reported as {strength:?}, not as the level"
        );
    }
}
