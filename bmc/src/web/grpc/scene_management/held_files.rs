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

//! A save adds no picture the device does not hold.

use bmc_intl::{Intl, format_message};

use crate::web::grpc::shared::FieldViolations;

/// Words the pictures at `paths` that the device no longer holds.
pub(super) fn pictures_gone(intl: &Intl, paths: &[String]) -> FieldViolations {
    let mut violations = FieldViolations::new();
    for path in paths {
        violations.push(
            // The row's own path, so the web app marks the one picture to upload again.
            format!("params{path}"),
            format_message!(
                intl,
                default_message: "A picture is no longer on the device. Upload it again.",
                description: "Error on saving a widget whose picture the device has deleted, e.g. after the settings stayed open for a day",
            ),
        );
    }
    violations
}
