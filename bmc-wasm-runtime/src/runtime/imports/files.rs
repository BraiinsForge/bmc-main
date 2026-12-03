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

//! Opening the stored files a widget's file params name.

use std::fs::File;
use std::path::Path;

use anyhow::Result;
use bmc_wasm_protocol::{FetchOutcome, FetchRequestId};
use bmc_widget_manifest::{FileHash, MAX_FILE_BYTES};
use wasmi::{Caller, Linker};

use super::super::memory::read_string;
use crate::host_api::{CompletedFetch, FetchCompletionContext, HostState, RetainedBody};
use crate::log_once::warn_once;

pub(super) fn register(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_file_open",
        |mut caller: Caller<'_, HostState>, hash_ptr: u32, hash_len: u32| -> u32 {
            let Some(hash) = read_string(&caller, hash_ptr, hash_len) else {
                return 0;
            };
            let state = caller.data_mut();
            let Ok(hash) = FileHash::parse(&hash) else {
                warn_once!(
                    state.logged_sites,
                    instance_id = %state.instance_id,
                    "host_file_open refused: the argument is no file id"
                );
                return 0;
            };
            let Some(path) = state.files.get(&hash).cloned() else {
                warn_once!(
                    state.logged_sites,
                    instance_id = %state.instance_id,
                    "host_file_open refused: the widget's params name no such file"
                );
                return 0;
            };
            if state.fetch_slots_used() >= state.resource_limits.max_fetches {
                tracing::warn!(
                    max_fetches = state.resource_limits.max_fetches,
                    "host_file_open refused: runtime fetch limit reached"
                );
                return 0;
            }
            let request_id = FetchRequestId::alloc(&mut state.next_request_id);
            let settle = state.fetches.accept_file(request_id);
            state.fetch_body_refs.insert(request_id);
            std::thread::spawn(move || {
                let settled = match open_within_cap(&path) {
                    Ok(body) => CompletedFetch {
                        request_id,
                        status: FetchOutcome::Http(200).to_wire(),
                        headers: Vec::new(),
                        body,
                        context: FetchCompletionContext::Normal,
                    },
                    Err(outcome) => CompletedFetch::host_decided(
                        request_id,
                        outcome.to_wire(),
                        Vec::new(),
                        FetchCompletionContext::Normal,
                    ),
                };
                let _ = settle.send(settled);
            });
            request_id.to_wire()
        },
    )?;
    Ok(())
}

fn open_within_cap(path: &Path) -> Result<RetainedBody, FetchOutcome> {
    let opened = File::open(path).and_then(|file| Ok((file.metadata()?.len(), file)));
    let (len, file) = opened.map_err(|error| {
        tracing::warn!(%error, path = %path.display(), "host_file_open: the stored file cannot be opened");
        FetchOutcome::Refused
    })?;
    match usize::try_from(len) {
        Ok(len) if len <= MAX_FILE_BYTES => Ok(RetainedBody::File { file, len }),
        Ok(_) | Err(_) => {
            tracing::warn!(len, path = %path.display(), "host_file_open: the stored file is over the cap");
            Err(FetchOutcome::BodyTooLarge)
        }
    }
}
