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

//! The number format over gRPC, a fixed one or following the device language.

use bmc_grpc::web::{ConfigurationServiceClient, NumberFormat, SetNumberFormatRequest};
use bmc_platform::Product;
use buffa_types::google::protobuf::Empty;

use super::boser_managed::{production_router, production_router_offering_languages, with_session};
use super::{grpc, transport};

#[tokio::test]
async fn without_the_languages_numbers_cannot_follow_them() {
    let (_dir, router) = production_router(Product::Bmc100).await;
    let client = ConfigurationServiceClient::new(transport(with_session(router)), grpc());

    client
        .set_number_format(SetNumberFormatRequest {
            number_format: NumberFormat::FollowLanguage.into(),
        })
        .await
        .expect_err("BUG: no picker offers Follow without the languages");
}

#[tokio::test]
async fn a_set_number_format_is_the_one_the_settings_report() {
    let (_dir, router) = production_router_offering_languages(Product::Bmc100).await;
    let client = ConfigurationServiceClient::new(transport(with_session(router)), grpc());

    for format in [
        NumberFormat::FollowLanguage,
        NumberFormat::SpaceGroupCommaDecimal,
        NumberFormat::CommaGroupDotDecimal,
        NumberFormat::DotGroupCommaDecimal,
        NumberFormat::SpaceGroupDotDecimal,
    ] {
        client
            .set_number_format(SetNumberFormatRequest {
                number_format: format.into(),
            })
            .await
            .unwrap_or_else(|error| panic!("BUG: {format:?} is taken: {error:?}"));
        let settings = client
            .get_general_settings_data(Empty::default())
            .await
            .expect("BUG: the settings are read")
            .into_owned();
        assert_eq!(settings.number_format.as_known(), Some(format));
    }
}
