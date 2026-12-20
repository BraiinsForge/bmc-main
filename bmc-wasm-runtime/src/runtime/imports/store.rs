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

//! Catalogue browse and widget install guest imports.
//!
//! Answers reach the guest as system snapshot fields,
//! so a list or a status fires `on_system_update`.

use anyhow::Result;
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
    Ok(())
}

/// Asks to install the package under a fresh id: the id, or 0 when refused.
fn install(mut caller: Caller<'_, HostState>, package_ptr: u32, package_len: u32) -> u32 {
    if !forbid_unload(&mut caller, "host_store_install") {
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
    if send(
        state,
        StoreRequest::Install {
            request_id,
            package,
        },
    ) {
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
