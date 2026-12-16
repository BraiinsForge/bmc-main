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

//! The date layout over gRPC, a fixed one or following the device language,
//! and what a fresh setup offers and takes for both formats.

use bmc_grpc::web::{
    ConfigurationServiceClient, DateFormat, InitialSetupServiceClient, NumberFormat,
    SetDateFormatRequest, SettingsRequest, TemperatureUnit, TimeFormat, UnitSystem,
};
use bmc_platform::Product;
use buffa::Enumeration as _;
use buffa_types::google::protobuf::Empty;

use crate::i18n::Languages;

use super::boser_managed::{
    I18N_MARKER, production_router, production_router_offering_languages, with_session,
};
use super::{grpc, transport, violation_fields};

async fn router(languages: Languages) -> (tempfile::TempDir, axum::Router) {
    match languages {
        Languages::Offered => production_router_offering_languages(Product::Bmc100).await,
        Languages::Off => production_router(Product::Bmc100).await,
    }
}

#[tokio::test]
async fn a_fresh_setup_offers_formats_that_follow_the_language_only_with_the_languages() {
    for (languages, formats) in [
        (
            Languages::Offered,
            (DateFormat::FollowLanguage, NumberFormat::FollowLanguage),
        ),
        (
            Languages::Off,
            (
                DateFormat::DdMmYyyyDot,
                NumberFormat::SpaceGroupCommaDecimal,
            ),
        ),
    ] {
        let (_dir, router) = router(languages).await;

        let offered = InitialSetupServiceClient::new(transport(router), grpc())
            .get_settings_data(Empty::default())
            .await
            .expect("BUG: the setup form is offered while the setup is pending")
            .into_owned();
        assert_eq!(
            (
                offered.date_format.as_known(),
                offered.number_format.as_known()
            ),
            (Some(formats.0), Some(formats.1)),
            "{languages:?}"
        );
    }
}

/// The stub runs the miner's setup, which refuses a form without a pool,
/// so only the refused fields tell the two apart.
#[tokio::test]
async fn a_setup_takes_follow_only_with_the_languages() {
    for (languages, refused) in [
        (Languages::Offered, vec![]),
        (Languages::Off, vec!["date_format", "number_format"]),
    ] {
        let (_dir, router) = router(languages).await;

        let error = InitialSetupServiceClient::new(transport(router), grpc())
            .setup_device(SettingsRequest {
                timezone_id: "Europe/Prague".to_owned(),
                time_format: TimeFormat::TimeFormat24Hour.into(),
                date_format: DateFormat::FollowLanguage.into(),
                number_format: NumberFormat::FollowLanguage.into(),
                temperature_unit: TemperatureUnit::Celsius.into(),
                unit_system: UnitSystem::Metric.into(),
                ..SettingsRequest::default()
            })
            .await
            .expect_err("BUG: the form names no pool");

        let fields = violation_fields(&error);
        assert!(
            fields.iter().any(|field| field == "pool"),
            "{languages:?}: the miner's setup refuses the missing pool, got {fields:?}"
        );
        let follow_refused: Vec<&str> = fields
            .iter()
            .map(String::as_str)
            .filter(|field| matches!(*field, "date_format" | "number_format"))
            .collect();
        assert_eq!(follow_refused, refused, "{languages:?}");
    }
}

#[tokio::test]
async fn without_the_languages_dates_cannot_follow_them() {
    let (_dir, router) = production_router(Product::Bmc100).await;
    let client = ConfigurationServiceClient::new(transport(with_session(router)), grpc());

    client
        .set_date_format(SetDateFormatRequest {
            date_format: DateFormat::FollowLanguage.into(),
        })
        .await
        .expect_err("BUG: no picker offers Follow without the languages");
}

#[tokio::test]
async fn once_the_languages_are_off_stored_follow_reads_as_todays_layout() {
    let (dir, router) = production_router_offering_languages(Product::Bmc100).await;
    let client = ConfigurationServiceClient::new(transport(with_session(router)), grpc());
    client
        .set_date_format(SetDateFormatRequest {
            date_format: DateFormat::FollowLanguage.into(),
        })
        .await
        .expect("BUG: Follow is taken while the languages are on");

    std::fs::remove_file(dir.path().join(I18N_MARKER)).expect("BUG: the marker was written");
    let settings = client
        .get_general_settings_data(Empty::default())
        .await
        .expect("BUG: the settings are read")
        .into_owned();
    assert_eq!(
        settings.date_format.as_known(),
        Some(DateFormat::DdMmYyyyDot)
    );
}

#[tokio::test]
async fn a_set_date_layout_is_the_one_the_settings_report() {
    let (_dir, router) = production_router_offering_languages(Product::Bmc100).await;
    let client = ConfigurationServiceClient::new(transport(with_session(router)), grpc());

    for &layout in DateFormat::values() {
        if layout == DateFormat::Unspecified {
            continue;
        }
        client
            .set_date_format(SetDateFormatRequest {
                date_format: layout.into(),
            })
            .await
            .unwrap_or_else(|error| panic!("BUG: {layout:?} is taken: {error:?}"));
        let settings = client
            .get_general_settings_data(Empty::default())
            .await
            .expect("BUG: the settings are read")
            .into_owned();
        assert_eq!(settings.date_format.as_known(), Some(layout));
    }
}
