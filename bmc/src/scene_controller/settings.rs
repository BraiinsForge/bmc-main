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

//! A widget's settings and accounts checked against its manifest,
//! with what is wrong named in the domain's terms for each client to word.

use std::collections::{BTreeMap, HashMap};
use std::hash::BuildHasher;
use std::str::FromStr as _;

use bmc_field_schema::{MissingValues, UnreadableValue, Violation};
use bmc_widget_manifest::{CredentialKey, Manifest, ParamKey, ParamValue};
use indexmap::IndexMap;

use super::SceneError;
use crate::data::{Account, AccountId};

/// A widget's settings as a client sends them, each value read already or failed to read.
pub(crate) type WidgetValues = BTreeMap<String, Result<ParamValue, UnreadableValue>>;

/// What a client asks of a widget's settings and accounts.
/// `None` keeps what the widget has; a new widget starts from its manifest's defaults.
#[derive(Debug, Clone, Default)]
pub(crate) struct WidgetSettings {
    pub(crate) params: Option<WidgetValues>,
    pub(crate) credential_bindings: Option<HashMap<String, String>>,
}

/// Why an account cannot be bound to a widget's slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialRefusal {
    AccountNotFound,
    OtherAccountType,
    /// The widget has no slot of that name.
    SlotUnused,
}

/// One binding refused, by the slot it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CredentialViolation {
    pub(crate) slot: String,
    pub(crate) refusal: CredentialRefusal,
}

/// `values` projected onto `manifest`'s params, a missing one handled as `missing` says.
pub(crate) fn widget_params(
    manifest: &Manifest,
    values: &WidgetValues,
    missing: MissingValues,
) -> Result<BTreeMap<ParamKey, ParamValue>, Vec<Violation>> {
    bmc_field_schema::validate_values(&manifest.params, values, missing)
}

/// `bindings` checked against `manifest`'s slots and the stored `accounts`.
/// A required slot left unbound is no violation:
/// an owner may save a widget before creating the account it needs.
///
/// Read `accounts` under the config write lock that also stores the result:
/// a removal slipping between check and store would persist a binding
/// with no account behind it, the state the delete cascade exists to prevent.
pub(crate) fn credential_bindings<S: BuildHasher>(
    manifest: &Manifest,
    bindings: &HashMap<String, String, S>,
    accounts: &IndexMap<AccountId, Account>,
) -> Result<BTreeMap<CredentialKey, AccountId>, Vec<CredentialViolation>> {
    let mut violations = Vec::new();
    let mut typed = BTreeMap::new();
    for (key, slot) in &manifest.credentials {
        // The web app's "— None —" sends an empty id rather than dropping the key.
        let Some(raw) = bindings.get(key.as_str()).filter(|id| !id.is_empty()) else {
            continue;
        };
        let refusal = match AccountId::from_str(raw)
            .ok()
            .and_then(|id| accounts.get_key_value(&id))
        {
            None => CredentialRefusal::AccountNotFound,
            Some((_, account)) if account.type_id != slot.type_id => {
                CredentialRefusal::OtherAccountType
            }
            Some((id, _)) => {
                typed.insert(key.clone(), id.clone());
                continue;
            }
        };
        violations.push(CredentialViolation {
            slot: key.as_str().to_owned(),
            refusal,
        });
    }
    violations.extend(
        bindings
            .keys()
            .filter(|key| !manifest.credentials.contains_key(key.as_str()))
            .map(|key| CredentialViolation {
                slot: key.clone(),
                refusal: CredentialRefusal::SlotUnused,
            }),
    );
    if violations.is_empty() {
        Ok(typed)
    } else {
        Err(violations)
    }
}

impl From<Vec<CredentialViolation>> for SceneError {
    fn from(violations: Vec<CredentialViolation>) -> Self {
        Self::CredentialsRefused(violations)
    }
}
