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

//! Cross-registry eviction primitive exposed to guests.
//!
//! `host_evict_prefix(prefix)` drops every icon, bitmap, mesh, and audio
//! sample whose tag starts with the given prefix, plus any active rodio
//! sinks for evicted audio IDs.
//! `host_evict_all()` sweeps the widget's whole namespace in one call.
//! Both evict audio at once. Outside a render scope, or when GPU access is refused,
//! the renderer assets wait for the next scope and the count covers only the audio.

use anyhow::Result;
use bmc_render::renderer::Renderer;
use wasmi::{Caller, Linker};

use crate::host_api::{DeferredEviction, HostState};

use super::super::memory::read_string;

pub(crate) fn evict_renderer_assets(
    renderer: &mut dyn Renderer,
    state: &mut HostState,
    eviction: &DeferredEviction,
) -> Result<usize, wasmi::Error> {
    let namespaced = namespaced_prefix(state, eviction);
    if renderer.evict_prefix_requires_gpu_access(&namespaced) {
        super::require_renderer_gpu_access(state)?;
    }
    let rend = renderer.evict_prefix(&namespaced);
    forget_renderer_assets(state, eviction);
    Ok(rend)
}

fn namespaced_prefix(state: &HostState, eviction: &DeferredEviction) -> String {
    match eviction {
        DeferredEviction::All => state.instance_namespace().to_owned(),
        DeferredEviction::Prefix(prefix) => state.namespaced_tag(prefix),
    }
}

fn forget_renderer_assets(state: &mut HostState, eviction: &DeferredEviction) {
    match eviction {
        DeferredEviction::All => state.renderer_assets.clear(),
        DeferredEviction::Prefix(prefix) => state.renderer_assets.remove_prefix(prefix),
    }
}

fn evict(caller: &mut Caller<'_, HostState>, eviction: DeferredEviction) -> u32 {
    let namespaced = namespaced_prefix(caller.data(), &eviction);
    // Audio registers without a renderer, so a queued audio eviction
    // would also drop a sample registered after this call.
    let audio_evicted = caller.data_mut().evict_audio_prefix(&namespaced);
    let renderer_evicted = if caller.data().renderer_ptr.is_some() {
        super::with_renderer_and_state(caller, |renderer, state| {
            evict_renderer_assets(renderer, state, &eviction)
        })
        .and_then(std::convert::identity)
        .ok()
    } else {
        None
    };
    let renderer_evicted = renderer_evicted.unwrap_or_else(|| {
        // Registrations before the flush read the ledger, so it forgets the tags now.
        let state = caller.data_mut();
        forget_renderer_assets(state, &eviction);
        if eviction == DeferredEviction::All {
            state.deferred_evictions.clear();
        }
        state.deferred_evictions.insert(eviction);
        0
    });
    u32::try_from(audio_evicted + renderer_evicted).unwrap_or(u32::MAX)
}

pub(super) fn register(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_evict_prefix",
        |mut caller: Caller<'_, HostState>, prefix_ptr: u32, prefix_len: u32| -> u32 {
            let Some(prefix) = read_string(&caller, prefix_ptr, prefix_len) else {
                return 0;
            };
            evict(&mut caller, DeferredEviction::Prefix(prefix))
        },
    )?;
    linker.func_wrap(
        "env",
        "host_evict_all",
        |mut caller: Caller<'_, HostState>| -> u32 { evict(&mut caller, DeferredEviction::All) },
    )?;
    Ok(())
}
