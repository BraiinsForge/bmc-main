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

//! Catalogue browse and widget install and uninstall guest imports.
//!
//! Answers reach the guest as system snapshot fields,
//! so a list or a status fires `on_system_update`.

use anyhow::Result;
use bmc_wasm_protocol::FetchRequestId;
use bmc_widget_protocol::{MAX_PACKAGE_FILE_BYTES, PackageFile};
use wasmi::{Caller, Linker};

use crate::host_api::HostState;
use crate::store_request::{MAX_STORE_PACKAGE_NAME_BYTES, StoreRequest};

use super::super::memory::read_string;
use super::guards::forbid_unload;

pub(super) fn register(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_store_list",
        |mut caller: Caller<'_, HostState>| -> u32 {
            if !forbid_unload(&mut caller, "host_store_list") {
                return 0;
            }
            u32::from(send(caller.data(), StoreRequest::ListInstallable))
        },
    )?;
    linker.func_wrap("env", "host_store_install", install)?;
    linker.func_wrap("env", "host_store_install_fetched", install_fetched)?;
    linker.func_wrap("env", "host_store_uninstall", uninstall)?;
    Ok(())
}

/// Asks to install the package under a fresh id: the id, or 0 when refused.
fn install(caller: Caller<'_, HostState>, package_ptr: u32, package_len: u32) -> u32 {
    request_package(
        caller,
        "host_store_install",
        package_ptr,
        package_len,
        |request_id, package| StoreRequest::Install {
            request_id,
            package,
        },
    )
}

/// Asks to install the package archive the fetch `fetch_request_id` kept on the host,
/// taking the body as a decode does: the id, or 0 when refused.
fn install_fetched(mut caller: Caller<'_, HostState>, fetch_request_id: u32) -> u32 {
    if !forbid_unload(&mut caller, "host_store_install_fetched") {
        return 0;
    }
    let Some(fetch_request_id) = FetchRequestId::from_wire(fetch_request_id) else {
        return 0;
    };
    let state = caller.data_mut();
    if state.store_request_sender.is_none() {
        return 0;
    }
    let Some(body) = state.active_fetch_bodies.remove(&fetch_request_id) else {
        tracing::warn!("host_store_install_fetched refused: no kept body for the fetch");
        return 0;
    };
    let package = match body.into_bytes() {
        Ok(package) => package,
        Err(error) => {
            tracing::warn!(%error, "host_store_install_fetched refused: the body could not be read");
            return 0;
        }
    };
    if u32::try_from(package.len()).map_or(true, |len| len > MAX_PACKAGE_FILE_BYTES) {
        tracing::warn!(
            bytes = package.len(),
            "host_store_install_fetched refused: over the package file cap"
        );
        return 0;
    }
    let request_id = next_request_id(state);
    if send(
        state,
        StoreRequest::InstallFile {
            request_id,
            package: PackageFile(package),
        },
    ) {
        request_id
    } else {
        0
    }
}

/// Asks to uninstall the package under a fresh id: the id, or 0 when refused.
fn uninstall(caller: Caller<'_, HostState>, package_ptr: u32, package_len: u32) -> u32 {
    request_package(
        caller,
        "host_store_uninstall",
        package_ptr,
        package_len,
        |request_id, package| StoreRequest::Uninstall {
            request_id,
            package,
        },
    )
}

fn request_package(
    mut caller: Caller<'_, HostState>,
    import: &'static str,
    package_ptr: u32,
    package_len: u32,
    request: impl FnOnce(u32, String) -> StoreRequest,
) -> u32 {
    if !forbid_unload(&mut caller, import) {
        return 0;
    }
    if package_len > MAX_STORE_PACKAGE_NAME_BYTES {
        return 0;
    }
    let Some(package) = read_string(&caller, package_ptr, package_len) else {
        return 0;
    };
    let state = caller.data_mut();
    let request_id = next_request_id(state);
    if send(state, request(request_id, package)) {
        request_id
    } else {
        0
    }
}

fn next_request_id(state: &mut HostState) -> u32 {
    let request_id = state.store_request_next;
    state.store_request_next = request_id.checked_add(1).unwrap_or(1);
    request_id
}

/// Whether the host has a store with room to take the request.
fn send(state: &HostState, request: StoreRequest) -> bool {
    state
        .store_request_sender
        .as_ref()
        .is_some_and(|tx| tx.try_send(request).is_ok())
}
