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

use std::collections::{BTreeMap, BTreeSet};

use bmc_field_schema::FileHash;
use bmc_intl::{Intl, format_message};
use bmc_widget_manifest::{Manifest, ParamKey, ParamValue};
use connectrpc::ConnectError;

use super::bad_request_status;
use crate::uploads::UploadStore;
use crate::web::grpc::shared::FieldViolations;

/// Call with the config write lock held, so the upload sweep cannot delete a file between this check and the save.
/// A picture the widget's `saved` params already name passes unchecked: the sweep keeps every file the config names,
/// and one a data partition reset lost must not stop the widget from being moved.
pub(super) fn require_held_files(
    intl: &Intl,
    manifest: &Manifest,
    params: &BTreeMap<ParamKey, ParamValue>,
    saved: Option<&BTreeMap<ParamKey, ParamValue>>,
    store: &UploadStore,
) -> Result<(), ConnectError> {
    let already_saved: BTreeSet<FileHash> = saved
        .map(|saved| bmc_field_schema::file_refs(&manifest.params, saved))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, hash)| hash)
        .collect();
    let mut violations = FieldViolations::new();
    for (path, hash) in bmc_field_schema::file_refs(&manifest.params, params) {
        if !already_saved.contains(&hash) && !store.contains(&hash) {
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
    }
    if violations.is_empty() {
        Ok(())
    } else {
        Err(bad_request_status(intl, violations))
    }
}
