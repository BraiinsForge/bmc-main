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

use super::configuration_service::{map_date_layout_to_proto, map_number_style_to_proto};
use super::intl::intl;
use super::language::save_language;
use super::system::into_grpc_timezone;
use crate::config::ConfigHandle;
use crate::i18n::{I18nMarker, Languages};
use crate::initial_setup::{DeviceSetupError, WifiSetupError};
use crate::web::grpc::network::{
    into_network_config, parse_network_config, scan_wifi_response, try_into_wifi_network_config,
};
use crate::web::grpc::shared::{
    StatusExt as _, ToStatus, bad_request, internal_error, missing_value, require_state,
    try_from_number_style, violation,
};
use crate::wifi_setup::SetupJoin;
use crate::{
    BmcManager,
    initial_setup::{DeviceSetupConfig, InitialSetup, MinerSetupParams, PoolEntry, SkipWifiError},
    manager::{BmcState, WifiNetworkConfig},
};
use bmc_grpc::google::rpc::bad_request::FieldViolation;
use bmc_grpc::web::{
    DateFormat, InitialSetupService as GrpcInitialSetupService, PoolConfig, ScanWifiResponse,
    SetLanguageRequest, SetWifiRequest, SettingsDataResponse, SettingsRequest, TemperatureUnit,
    TimeFormat, UnitSystem,
};
use bmc_intl::{Intl, format_message};
use bmc_net_types::network::HostnameError;
use bmc_platform::HardwareProfile;
use buffa::EnumValue;
use buffa_types::google::protobuf::{BoolValue, Empty};
use connectrpc::{ConnectError, RequestContext, Response, ServiceRequest, ServiceResult};

const SOLO_POOL_URL: &str = "stratum+tcp://solo.stratum.braiins.com:3333";
use bmc_shared_time::time::{DateLayout, TimeSystem, Timezone};
use bmc_shared_utils::temperature::TemperatureUnit as ConfigTemperatureUnit;
use bmc_shared_utils::unit_system::UnitSystem as ConfigUnitSystem;
use bmc_upgrade::firmware::FirmwareIndex;
use std::{str::FromStr, sync::Arc};
use tokio::sync::RwLock;
use tracing::{error, info, warn};

#[derive(Clone)]
pub(crate) struct InitialSetupService<T>
where
    T: BmcManager,
{
    manager: Arc<T>,
    product_setup: Arc<dyn ProductSetup>,
    config_handle: Arc<RwLock<ConfigHandle>>,
    i18n: I18nMarker,
}

impl<T> InitialSetupService<T>
where
    T: BmcManager,
{
    pub(crate) fn new<F: FirmwareIndex>(
        manager: Arc<T>,
        initial_setup: InitialSetup<T, F>,
        i18n: I18nMarker,
    ) -> Self {
        let mining_supported = HardwareProfile::for_product(manager.platform().product())
            .capabilities()
            .mining_supported;
        let config_handle = initial_setup.config_handle();
        let product_setup: Arc<dyn ProductSetup> = if mining_supported {
            Arc::new(MinerSetup::new(initial_setup))
        } else {
            Arc::new(DisplaySetup::new(initial_setup))
        };
        Self {
            manager,
            product_setup,
            config_handle,
            i18n,
        }
    }

    async fn require_device_settings_step(&self, intl: &Intl) -> Result<BmcState, ConnectError> {
        require_state(
            &*self.manager,
            crate::initial_setup::at_settings_step,
            || {
                format_message!(
                    intl,
                    default_message: "This is only available at the device settings step of the setup.",
                    description: "Error when the setup's device settings form is used while the device is at another step",
                )
            },
        )
        .await
    }

    async fn require_wifi_setup(&self, intl: &Intl) -> Result<BmcState, ConnectError> {
        require_state(
            &*self.manager,
            |state| crate::wifi_setup::setup_join(state).is_some(),
            || {
                format_message!(
                    intl,
                    default_message: "This is only available while the device's Wi-Fi is being set up.",
                    description: "Error when the setup's Wi-Fi step is used while the device is not waiting for Wi-Fi settings",
                )
            },
        )
        .await
    }

    async fn require_setup(&self, intl: &Intl) -> Result<BmcState, ConnectError> {
        require_state(
            &*self.manager,
            |state| match state {
                BmcState::FactoryDefault | BmcState::SetupPending | BmcState::WifiReconfiguration => {
                    true
                }
                BmcState::Operational | BmcState::Unsupported => false,
            },
            || {
                format_message!(
                    intl,
                    default_message: "This is only available while the device is being set up.",
                    description: "Error when the setup's language picker is used on a device that has finished its setup",
                )
            },
        )
        .await
    }
}

impl<T> GrpcInitialSetupService for InitialSetupService<T>
where
    T: BmcManager,
{
    async fn set_wifi(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, SetWifiRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        let state = self.require_wifi_setup(&intl).await?;

        if crate::wifi_setup::is_blank_name(request.ssid) {
            return Err(bad_request(
                &intl,
                vec![violation("ssid", missing_value(&intl))],
            ));
        }

        let config = try_into_wifi_network_config(&intl, request.to_owned_message())?;
        let Some(setup) = crate::wifi_setup::setup_join(state) else {
            return Err(internal_error(
                &intl,
                "the Wi-Fi setup gate let a non-setup state in",
            ));
        };

        self.product_setup
            .connect_wifi(config, setup)
            .or_status(&intl)?;
        Response::ok(Empty::default())
    }

    async fn skip_wifi(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        self.require_wifi_setup(&intl).await?;
        self.product_setup.skip_wifi(&intl).await?;
        Response::ok(Empty::default())
    }

    async fn scan_wifi(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<ScanWifiResponse> {
        let intl = intl(&ctx);
        self.require_wifi_setup(&intl).await?;

        Response::ok(scan_wifi_response(&intl, self.manager.clone()).await?)
    }

    async fn get_settings_data(
        &self,
        ctx: RequestContext,
        _request: ServiceRequest<'_, Empty>,
    ) -> ServiceResult<SettingsDataResponse> {
        let intl = intl(&ctx);
        self.require_device_settings_step(&intl).await?;
        if self.product_setup.in_progress() {
            return Err(ConnectError::unavailable(format_message!(
                intl,
                default_message: "The device is still applying the settings from the setup.",
                description: "Error when the setup's settings are asked for while the device is still applying them",
            )));
        }

        let timezones = Timezone::list().iter().map(into_grpc_timezone).collect();
        let (date_format, number_format) = self
            .config_handle
            .read()
            .await
            .localization_config()
            .formats(self.i18n.languages());
        let hostname = self.manager.network_manager().hostname().await;
        let network = self
            .manager
            .network_manager()
            .network_config()
            .await
            .as_ref()
            .map(into_network_config);

        let mining_supported = HardwareProfile::for_product(self.manager.platform().product())
            .capabilities()
            .mining_supported;
        let pool = mining_supported.then(|| PoolConfig {
            url: SOLO_POOL_URL.to_owned(),
            user: String::new(),
            password: None,
        });

        Response::ok(SettingsDataResponse {
            timezones,
            timezone_id: Timezone::default().iana().to_owned(),
            data_collection: BoolValue {
                value: true,
                ..Default::default()
            }
            .into(),
            time_format: TimeFormat::TimeFormat24Hour.into(),
            date_format: map_date_layout_to_proto(date_format).into(),
            number_format: map_number_style_to_proto(number_format).into(),
            temperature_unit: TemperatureUnit::Celsius.into(),
            unit_system: UnitSystem::Metric.into(),
            pool: pool.into(),
            hostname,
            network: network.into(),
        })
    }

    async fn setup_device(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, SettingsRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        self.require_device_settings_step(&intl).await?;

        self.product_setup
            .setup_device(&intl, request.to_owned_message(), self.i18n.languages())
            .await?;

        Response::ok(Empty::default())
    }

    async fn set_language(
        &self,
        ctx: RequestContext,
        request: ServiceRequest<'_, SetLanguageRequest>,
    ) -> ServiceResult<Empty> {
        let intl = intl(&ctx);
        self.require_setup(&intl).await?;
        save_language(&intl, &self.config_handle, request.language).await?;
        Response::ok(Empty::default())
    }
}

/// Per-product initial-setup process. The wire format is shared; each product
/// implements the steps it actually runs.
#[async_trait::async_trait]
pub(crate) trait ProductSetup: Send + Sync {
    fn connect_wifi(
        &self,
        config: WifiNetworkConfig,
        setup: SetupJoin,
    ) -> Result<(), WifiSetupError>;
    async fn skip_wifi(&self, intl: &Intl) -> Result<(), ConnectError>;
    async fn setup_device(
        &self,
        intl: &Intl,
        request: SettingsRequest,
        languages: Languages,
    ) -> Result<(), ConnectError>;
    fn in_progress(&self) -> bool;
}

/// Display device (Deck)
pub(crate) struct DisplaySetup<T: BmcManager, F: FirmwareIndex> {
    inner: InitialSetup<T, F>,
}

impl<T: BmcManager, F: FirmwareIndex> DisplaySetup<T, F> {
    fn new(inner: InitialSetup<T, F>) -> Self {
        Self { inner }
    }
}

#[async_trait::async_trait]
impl<T: BmcManager, F: FirmwareIndex> ProductSetup for DisplaySetup<T, F> {
    fn connect_wifi(
        &self,
        config: WifiNetworkConfig,
        setup: SetupJoin,
    ) -> Result<(), WifiSetupError> {
        self.inner.connect_to_wifi(config, setup)
    }

    async fn skip_wifi(&self, intl: &Intl) -> Result<(), ConnectError> {
        Err(ConnectError::failed_precondition(format_message!(
            intl,
            default_message: "Wi-Fi setup is required on this device.",
            description: "Error when skipping the setup's Wi-Fi step on a device that cannot work without Wi-Fi",
        )))
    }

    fn in_progress(&self) -> bool {
        self.inner.in_progress()
    }

    async fn setup_device(
        &self,
        intl: &Intl,
        request: SettingsRequest,
        languages: Languages,
    ) -> Result<(), ConnectError> {
        let config =
            parse_device_setup(intl, request, languages).map_err(|v| bad_request(intl, v))?;
        self.inner.setup_device(config).await.or_status(intl)
    }
}

pub(crate) struct MinerSetup<T: BmcManager, F: FirmwareIndex> {
    inner: InitialSetup<T, F>,
}

impl<T: BmcManager, F: FirmwareIndex> MinerSetup<T, F> {
    fn new(inner: InitialSetup<T, F>) -> Self {
        Self { inner }
    }
}

#[async_trait::async_trait]
impl<T: BmcManager, F: FirmwareIndex> ProductSetup for MinerSetup<T, F> {
    fn connect_wifi(
        &self,
        config: WifiNetworkConfig,
        setup: SetupJoin,
    ) -> Result<(), WifiSetupError> {
        self.inner.connect_to_wifi(config, setup)
    }

    async fn skip_wifi(&self, intl: &Intl) -> Result<(), ConnectError> {
        self.inner.skip_wifi().await.or_status(intl)
    }

    fn in_progress(&self) -> bool {
        self.inner.in_progress()
    }

    async fn setup_device(
        &self,
        intl: &Intl,
        request: SettingsRequest,
        languages: Languages,
    ) -> Result<(), ConnectError> {
        // NOTE: every field is checked before anything is written, so a rejected
        // request leaves the device untouched and names each offending field.
        let pool = request.pool.clone().into_option();
        let hostname = request.hostname.clone();
        let mut field_violations = miner_form_violations(intl, pool.as_ref(), hostname.as_deref());

        let network = match request.network.as_option() {
            None => None,
            Some(config) => {
                match parse_network_config(intl, config, "network.protocol", "network.static.") {
                    Ok(config) => Some(config),
                    Err(violations) => {
                        field_violations.extend(violations);
                        None
                    }
                }
            }
        };

        let device = match parse_device_setup(intl, request, languages) {
            Ok(device) => Some(device),
            Err(violations) => {
                field_violations.extend(violations);
                None
            }
        };

        if !field_violations.is_empty() {
            return Err(bad_request(intl, field_violations));
        }
        let pool = pool.expect("BUG: a missing pool is reported as a field violation");
        let device = device.expect("BUG: an invalid device setup is reported as field violations");

        let params = MinerSetupParams {
            device,
            network,
            hostname,
            pool: PoolEntry {
                url: pool.url,
                user: pool.user,
                password: pool.password,
            },
        };

        self.inner.setup_miner(params).await.or_status(intl)
    }
}

fn hostname_refusal(intl: &Intl, error: &HostnameError) -> String {
    let count = |max: usize| u64::try_from(max).expect("BUG: a usize limit fits u64");
    match error {
        HostnameError::Empty => missing_value(intl),
        HostnameError::Character { .. } => format_message!(
            intl,
            default_message: "Use only letters, digits and hyphens, separated by dots",
            description: "Error under the device's hostname field",
        ),
        HostnameError::TooLong { max } => format_message!(
            intl,
            default_message: "{max, plural, one {Use at most {max} character} other {Use at most {max} characters}}",
            description: "Error under the device's hostname field when the name is too long, max is always 253",
            values: { max: count(*max) },
        ),
        HostnameError::EmptyLabel { .. } => format_message!(
            intl,
            default_message: "Don't start or end the name with a dot, or put two dots together",
            description: "Error under the device's hostname field when a dot leads, ends or doubles in the name",
        ),
        HostnameError::LabelTooLong { max, .. } => format_message!(
            intl,
            default_message: "{max, plural, one {Use at most {max} character between dots} other {Use at most {max} characters between dots}}",
            description: "Error under the device's hostname field when a part between dots is too long, max is always 63",
            values: { max: count(*max) },
        ),
        HostnameError::HyphenAtLabelEdge { .. } => format_message!(
            intl,
            default_message: "Don't start or end the name, or a part between dots, with a hyphen",
            description: "Error under the device's hostname field when a part between dots starts or ends with a hyphen",
        ),
    }
}

impl ToStatus for SkipWifiError {
    fn to_status(&self, intl: &Intl) -> ConnectError {
        match self {
            SkipWifiError::NoEthernet => ConnectError::failed_precondition(format_message!(
                intl,
                default_message: "Ethernet is not connected, so Wi-Fi setup is required.",
                description: "Error when skipping the setup's Wi-Fi step while no Ethernet cable is plugged in",
            )),
            SkipWifiError::InProgress => ConnectError::failed_precondition(format_message!(
                intl,
                default_message: "Wi-Fi setup is in progress.",
                description: "Error when a setup action is refused because the device is still connecting to Wi-Fi",
            )),
        }
    }
}

impl ToStatus for DeviceSetupError {
    fn to_status(&self, intl: &Intl) -> ConnectError {
        match self {
            DeviceSetupError::InProgress => info!("Initial setup refused: {self}"),
            // Logged where it failed, before the device reboots.
            DeviceSetupError::StartServices(_) => {}
            DeviceSetupError::NetworkNotReady => warn!("Initial setup failed: {self}"),
            DeviceSetupError::NoOutcome => error!("Initial setup failed: {self}"),
            DeviceSetupError::SetTimezone(cause)
            | DeviceSetupError::SetPassword(cause)
            | DeviceSetupError::SyncConfigData(cause)
            | DeviceSetupError::UpdateDeviceState(cause)
            | DeviceSetupError::EnableAutoUpgrade(cause)
            | DeviceSetupError::ApplyNetwork(cause)
            | DeviceSetupError::WritePoolConfig(cause) => {
                warn!(error = %format_args!("{cause:#}"), "Initial setup failed: {self}");
            }
        }
        match self {
            DeviceSetupError::InProgress => ConnectError::failed_precondition(format_message!(
                intl,
                default_message: "The device is still applying the settings from the setup.",
                description: "Error when the setup's final form is sent again while the device is still applying it",
            )),
            DeviceSetupError::SetTimezone(..)
            | DeviceSetupError::SetPassword(..)
            | DeviceSetupError::SyncConfigData(..)
            | DeviceSetupError::UpdateDeviceState(..)
            | DeviceSetupError::EnableAutoUpgrade(..)
            | DeviceSetupError::ApplyNetwork(..)
            | DeviceSetupError::NetworkNotReady
            | DeviceSetupError::NoOutcome
            | DeviceSetupError::WritePoolConfig(..)
            | DeviceSetupError::StartServices(..) => ConnectError::internal(format_message!(
                intl,
                default_message: "Failed to save the device settings!",
                description: "Error when the device could not apply the settings from the setup's final form",
            )),
        }
    }
}

fn miner_form_violations(
    intl: &Intl,
    pool: Option<&PoolConfig>,
    hostname: Option<&str>,
) -> Vec<FieldViolation> {
    let mut field_violations = vec![];

    match pool {
        None => field_violations.push(violation("pool", missing_value(intl))),
        Some(pool) => {
            if url::Url::parse(&pool.url).is_err() {
                let description = format_message!(
                    intl,
                    default_message: "Invalid URL!",
                    description: "Error under the mining pool's address field",
                );
                field_violations.push(violation("pool.url", description));
            }
            if pool.user.trim().is_empty() {
                field_violations.push(violation("pool.user", missing_value(intl)));
            }
        }
    }

    if let Some(hostname) = hostname
        && let Err(err) = bmc_net::validate_hostname(hostname)
    {
        warn!("Refused the hostname: {err}");
        field_violations.push(violation("hostname", hostname_refusal(intl, &err)));
    }

    field_violations
}

fn parse_device_setup(
    intl: &Intl,
    value: SettingsRequest,
    languages: Languages,
) -> Result<DeviceSetupConfig, Vec<FieldViolation>> {
    const REPORTED: &str = "BUG: an invalid field is reported as a field violation";
    let mut field_violations = vec![];

    let timezone = Timezone::from_str(&value.timezone_id).inspect_err(|_| {
        let description = format_message!(
            intl,
            default_message: "Choose a timezone",
            description: "Error under the timezone field when nothing valid is chosen",
        );
        field_violations.push(violation("timezone_id", description));
    });

    let time_system = try_from_time_format(intl, value.time_format)
        .inspect_err(|e: &FieldViolation| field_violations.push(e.clone()));

    let date_format = try_from_date_layout(intl, value.date_format, languages)
        .inspect_err(|e: &FieldViolation| field_violations.push(e.clone()));

    let number_format = try_from_number_style(intl, value.number_format, languages)
        .inspect_err(|e: &FieldViolation| field_violations.push(e.clone()));

    let temperature_unit = try_from_temperature_unit(intl, value.temperature_unit)
        .inspect_err(|e: &FieldViolation| field_violations.push(e.clone()));

    let unit_system = try_from_unit_system(intl, value.unit_system)
        .inspect_err(|e: &FieldViolation| field_violations.push(e.clone()));

    if !field_violations.is_empty() {
        return Err(field_violations);
    }
    let timezone = timezone.expect(REPORTED);
    let time_system = time_system.expect(REPORTED);
    let date_format = date_format.expect(REPORTED);
    let number_format = number_format.expect(REPORTED);
    let temperature_unit = temperature_unit.expect(REPORTED);
    let unit_system = unit_system.expect(REPORTED);

    Ok(DeviceSetupConfig {
        timezone,
        system_password: value.password,
        time_system,
        number_format,
        date_format,
        data_collection: value.data_collection,
        temperature_unit,
        unit_system,
    })
}

pub(crate) fn try_from_time_format(
    intl: &Intl,
    value: EnumValue<TimeFormat>,
) -> Result<bmc_shared_time::time::TimeSystem, FieldViolation> {
    match value
        .as_known()
        .unwrap_or(TimeFormat::TimeFormatUnspecified)
    {
        TimeFormat::TimeFormatUnspecified => Err(violation(
            "time_format",
            format_message!(
                intl,
                default_message: "Choose a time format",
                description: "Error under the 12 or 24 hour clock field when nothing is chosen",
            ),
        )),
        TimeFormat::TimeFormat12Hour => Ok(TimeSystem::Hour12),
        TimeFormat::TimeFormat24Hour => Ok(TimeSystem::Hour24),
    }
}

/// Without the languages no picker offers Follow,
/// so it is refused as if nothing were chosen.
pub(crate) fn try_from_date_layout(
    intl: &Intl,
    value: EnumValue<DateFormat>,
    languages: Languages,
) -> Result<DateLayout, FieldViolation> {
    use bmc_shared_time::time::DateFormat as Fixed;

    match value.as_known().unwrap_or(DateFormat::Unspecified) {
        DateFormat::FollowLanguage if languages == Languages::Offered => {
            Ok(DateLayout::FollowLanguage)
        }
        DateFormat::Unspecified | DateFormat::FollowLanguage => Err(violation(
            "date_format",
            format_message!(
                intl,
                default_message: "Choose a date format",
                description: "Error under the date format field when nothing is chosen",
            ),
        )),
        DateFormat::DdMmYyyyDot => Ok(DateLayout::Fixed(Fixed::DdMmYyyyDot)),
        DateFormat::DdMmYyyySlash => Ok(DateLayout::Fixed(Fixed::DdMmYyyySlash)),
        DateFormat::DMYyyySlash => Ok(DateLayout::Fixed(Fixed::DMYyyySlash)),
        DateFormat::MDYyyySlash => Ok(DateLayout::Fixed(Fixed::MDYyyySlash)),
        DateFormat::DdMmYyyyDash => Ok(DateLayout::Fixed(Fixed::DdMmYyyyDash)),
        DateFormat::YyyyMDSlash => Ok(DateLayout::Fixed(Fixed::YyyyMDSlash)),
        DateFormat::YyyyMmDdDot => Ok(DateLayout::Fixed(Fixed::YyyyMmDdDot)),
        DateFormat::YyyyMmDdDash => Ok(DateLayout::Fixed(Fixed::YyyyMmDdDash)),
    }
}

pub(crate) fn try_from_temperature_unit(
    intl: &Intl,
    value: EnumValue<TemperatureUnit>,
) -> Result<ConfigTemperatureUnit, FieldViolation> {
    match value.as_known().unwrap_or(TemperatureUnit::Unspecified) {
        TemperatureUnit::Unspecified => Err(violation(
            "temperature_unit",
            format_message!(
                intl,
                default_message: "Choose a temperature unit",
                description: "Error under the temperature unit field when nothing is chosen",
            ),
        )),
        TemperatureUnit::Celsius => Ok(ConfigTemperatureUnit::Celsius),
        TemperatureUnit::Fahrenheit => Ok(ConfigTemperatureUnit::Fahrenheit),
    }
}

pub(crate) fn try_from_unit_system(
    intl: &Intl,
    value: EnumValue<UnitSystem>,
) -> Result<ConfigUnitSystem, FieldViolation> {
    match value.as_known().unwrap_or(UnitSystem::Unspecified) {
        UnitSystem::Unspecified => Err(violation(
            "unit_system",
            format_message!(
                intl,
                default_message: "Choose a unit system",
                description: "Error under the metric or imperial field when nothing is chosen",
            ),
        )),
        UnitSystem::Metric => Ok(ConfigUnitSystem::Metric),
        UnitSystem::Imperial => Ok(ConfigUnitSystem::Imperial),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_upgrade::{self, SystemUpgradeService};
    use crate::test_support::{
        StubFirmwareIndex, StubManager, StubPackageBackend, StubWidgetLifecycle,
    };
    use crate::web::grpc::tests::{
        assert_worded, no_session, reasons, status_text, the_reason, violation_fields, wire_request,
    };
    use bmc_grpc::web::{
        NetworkConfig, NetworkConfigStatic, NumberFormat, network_config::Protocol,
    };
    use bmc_intl::Language;
    use bmc_net::mock::MockNetworkManager;
    use bmc_platform::BosPlatform;
    use bmc_scheduler::JobScheduler;
    use bmc_shared_utils::number_format::NumberStyle;
    use connectrpc::ErrorCode;
    use std::sync::atomic::AtomicBool;
    use tokio::sync::watch;

    fn english() -> Arc<Intl> {
        bmc_intl::shared_formatter(Language::EN)
    }

    #[test]
    fn every_refused_setup_field_is_worded() {
        let bad_url = PoolConfig {
            url: "1".to_owned(),
            user: "1".to_owned(),
            ..PoolConfig::default()
        };
        assert_worded(|intl| {
            let mut refusals = vec![
                the_reason(miner_form_violations(intl, None, None)),
                the_reason(miner_form_violations(intl, Some(&bad_url), None)),
            ];
            let [_pool, hostname] = reasons(miner_form_violations(intl, None, Some("-")));
            refusals.push(hostname);
            refusals.extend(reasons::<6>(
                parse_device_setup(intl, SettingsRequest::default(), Languages::Offered)
                    .expect_err("BUG: an empty form leaves every field unchosen"),
            ));
            let hostname = String::new;
            refusals.extend(
                [
                    HostnameError::Character {
                        hostname: hostname(),
                    },
                    HostnameError::TooLong { max: 1 },
                    HostnameError::TooLong { max: 2 },
                    HostnameError::EmptyLabel {
                        hostname: hostname(),
                    },
                    HostnameError::LabelTooLong {
                        hostname: hostname(),
                        max: 1,
                    },
                    HostnameError::LabelTooLong {
                        hostname: hostname(),
                        max: 2,
                    },
                ]
                .iter()
                .map(|error| hostname_refusal(intl, error)),
            );
            refusals
        });
    }

    #[test]
    fn every_setup_status_is_worded() {
        assert_worded(|intl| {
            vec![
                status_text(&SkipWifiError::NoEthernet.to_status(intl)),
                status_text(&SkipWifiError::InProgress.to_status(intl)),
                status_text(&DeviceSetupError::SetPassword(anyhow::anyhow!("1")).to_status(intl)),
                status_text(&DeviceSetupError::InProgress.to_status(intl)),
            ]
        });
    }

    #[test]
    fn a_failed_device_setup_logs_its_cause_whoever_asks() {
        let (logs, _capturing) = crate::test_support::LogCapture::capture();

        let cause = anyhow::anyhow!("disk full").context("Failed to replace config file");
        let _ = DeviceSetupError::SyncConfigData(cause).to_status(&english());

        assert!(logs.text().contains("disk full"), "{}", logs.text());
    }

    #[test]
    fn an_empty_form_names_every_unchosen_field_in_english() {
        let violations =
            parse_device_setup(&english(), SettingsRequest::default(), Languages::Offered)
                .expect_err("BUG: an empty form leaves every field unchosen");

        let found: Vec<(&str, &str)> = violations
            .iter()
            .map(|v| (v.field.as_str(), v.description.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("timezone_id", "Choose a timezone"),
                ("time_format", "Choose a time format"),
                ("date_format", "Choose a date format"),
                ("number_format", "Choose a number format"),
                ("temperature_unit", "Choose a temperature unit"),
                ("unit_system", "Choose a unit system"),
            ]
        );
    }

    #[test]
    fn a_setup_can_have_dates_follow_the_language() {
        let form = SettingsRequest {
            timezone_id: "Europe/Prague".to_owned(),
            time_format: TimeFormat::TimeFormat24Hour.into(),
            date_format: DateFormat::FollowLanguage.into(),
            number_format: NumberFormat::SpaceGroupCommaDecimal.into(),
            temperature_unit: TemperatureUnit::Celsius.into(),
            unit_system: UnitSystem::Metric.into(),
            ..SettingsRequest::default()
        };

        let setup = parse_device_setup(&english(), form, Languages::Offered)
            .expect("BUG: every field is chosen");
        assert_eq!(setup.date_format, DateLayout::FollowLanguage);
    }

    #[test]
    fn a_setup_without_the_languages_refuses_to_follow_them() {
        let form = SettingsRequest {
            timezone_id: "Europe/Prague".to_owned(),
            time_format: TimeFormat::TimeFormat24Hour.into(),
            date_format: DateFormat::FollowLanguage.into(),
            number_format: NumberFormat::FollowLanguage.into(),
            temperature_unit: TemperatureUnit::Celsius.into(),
            unit_system: UnitSystem::Metric.into(),
            ..SettingsRequest::default()
        };

        let violations = parse_device_setup(&english(), form, Languages::Off)
            .expect_err("BUG: no picker offers Follow without the languages");
        let fields: Vec<&str> = violations.iter().map(|v| v.field.as_str()).collect();
        assert_eq!(fields, ["date_format", "number_format"]);
    }

    #[test]
    fn a_setup_can_have_numbers_follow_the_language() {
        let form = SettingsRequest {
            timezone_id: "Europe/Prague".to_owned(),
            time_format: TimeFormat::TimeFormat24Hour.into(),
            date_format: DateFormat::DdMmYyyyDot.into(),
            number_format: NumberFormat::FollowLanguage.into(),
            temperature_unit: TemperatureUnit::Celsius.into(),
            unit_system: UnitSystem::Metric.into(),
            ..SettingsRequest::default()
        };

        let setup = parse_device_setup(&english(), form, Languages::Offered)
            .expect("BUG: every field is chosen");
        assert_eq!(setup.number_format, NumberStyle::FollowLanguage);
    }

    #[test]
    fn a_request_asking_for_chinese_has_every_unchosen_field_named_in_it() {
        let violations = parse_device_setup(
            &crate::web::grpc::intl::asking_for("zh"),
            SettingsRequest::default(),
            Languages::Offered,
        )
        .expect_err("BUG: an empty form leaves every field unchosen");
        let english =
            parse_device_setup(&english(), SettingsRequest::default(), Languages::Offered)
                .expect_err("BUG: an empty form leaves every field unchosen");

        assert_eq!(violations.len(), english.len());
        for (worded, english) in violations.iter().zip(&english) {
            assert_eq!(worded.field, english.field);
            assert_ne!(worded.description, english.description, "worded in English");
        }
    }

    #[test]
    fn a_wrong_address_quotes_what_was_typed() {
        let config = NetworkConfig {
            protocol: Some(Protocol::Static(NetworkConfigStatic {
                address: "not-an-address".to_owned(),
                netmask: "255.255.255.0".to_owned(),
                gateway: "192.168.1.1".to_owned(),
                dns_servers: vec![],
            })),
        };

        let violations = parse_network_config(&english(), &config, "protocol", "")
            .expect_err("BUG: the address does not parse");

        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "address");
        assert_eq!(
            violations[0].description,
            "not-an-address is not a valid IPv4."
        );
    }

    #[test]
    fn a_refused_form_says_so_above_its_fields() {
        let error = bad_request(
            &english(),
            vec![violation("ssid", missing_value(&english()))],
        );

        assert_eq!(
            error.message.as_deref(),
            Some("Some of the fields are invalid.")
        );
        assert_eq!(violation_fields(&error), ["ssid"]);
    }

    #[test]
    fn a_refused_hostname_names_the_rule_it_breaks() {
        let refusal = |hostname: &str| {
            let error =
                bmc_net::validate_hostname(hostname).expect_err("BUG: the hostname breaks a rule");
            hostname_refusal(&english(), &error)
        };

        let characters = "Use only letters, digits and hyphens, separated by dots";
        let dots = "Don't start or end the name with a dot, or put two dots together";

        assert_eq!(refusal(""), "Missing value!");
        assert_eq!(refusal("host name"), characters);
        assert_eq!(refusal(&"设备".repeat(85)), characters);
        assert_eq!(
            refusal(&format!("{}ab", "abc.".repeat(63))),
            "Use at most 253 characters"
        );
        for hostname in ["miner..lan", ".miner", "miner."] {
            assert_eq!(refusal(hostname), dots, "{hostname:?}");
        }
        assert_eq!(
            refusal(&"a".repeat(64)),
            "Use at most 63 characters between dots"
        );
        assert_eq!(
            refusal("-miner"),
            "Don't start or end the name, or a part between dots, with a hyphen"
        );
    }

    #[tokio::test]
    async fn while_a_setup_applies_the_settings_the_page_is_told_to_ask_again() {
        let miner = Miner::at_the_settings_step(Arc::new(AtomicBool::new(true))).await;

        wire_request!(request, Empty::default());
        let error = miner
            .service
            .get_settings_data(no_session(), request)
            .await
            .expect_err("a running setup has not settled the settings step");

        assert_eq!(
            error.code,
            ErrorCode::Unavailable,
            "the setup page reads an answer as a lost request and FailedPrecondition as an applied one"
        );
    }

    /// A miner at the settings step whose setup flag is the one the test passes in.
    struct Miner {
        service: InitialSetupService<StubManager>,
        _dir: tempfile::TempDir,
        _timezone: watch::Sender<Timezone>,
    }

    impl Miner {
        async fn at_the_settings_step(in_progress: Arc<AtomicBool>) -> Self {
            let dir = tempfile::tempdir().expect("BUG: test tempdir creation must succeed");
            let platform = BosPlatform::Bmm1;
            let (config, _accounts) = ConfigHandle::init(
                dir.path().join("config.json"),
                crate::config::ConfigDefaults::for_tests(platform.product()),
            )
            .await;
            let manager = Arc::new(
                StubManager::with_network(MockNetworkManager::with_provisioning(false, true))
                    .on(platform),
            );
            let (timezone, timezone_receiver) = watch::channel(Timezone::default());
            let upgrades = SystemUpgradeService::new(
                StubFirmwareIndex,
                &dir.path().join("upgrade.img"),
                Arc::clone(&manager),
                system_upgrade::StateService::new(),
                JobScheduler::init(timezone_receiver, None).await,
                tokio::time::Instant::now(),
                HardwareProfile::for_product(platform.product()).capabilities(),
                Arc::new(StubPackageBackend),
                Arc::new(StubWidgetLifecycle),
                dir.path().join("pending-install.json"),
            );
            let setup = InitialSetup::new(
                Arc::clone(&manager),
                in_progress,
                Arc::new(RwLock::new(config)),
                upgrades,
            );
            Self {
                service: InitialSetupService::new(manager, setup, I18nMarker::unset()),
                _dir: dir,
                _timezone: timezone,
            }
        }
    }
}
