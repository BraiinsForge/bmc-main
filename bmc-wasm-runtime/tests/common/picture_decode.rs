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

//! Driving a widget's picture decodes to completion.

use std::ptr::NonNull;
use std::time::{Duration, Instant};

use bmc_render::renderer::prelude::*;
use bmc_render::renderer::test_support::ShapingRecorder;
use bmc_ui::BitmapId;
use bmc_wasm_runtime::WasmWidgetRuntime;

/// Generous: under a parallel test run the decode thread waits on every other test,
/// and a finished decode ends the wait at once.
pub(super) const IMAGE_DECODE_COMPLETION_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) fn recorder() -> ShapingRecorder {
    ShapingRecorder::new(64.0, 64.0)
}

pub(super) fn recorder_ptr(recorder: &mut ShapingRecorder) -> NonNull<dyn Renderer> {
    let raw: *mut dyn Renderer = std::ptr::addr_of_mut!(*recorder);
    NonNull::new(raw).expect("BUG: addr_of_mut! cannot produce null")
}

pub(super) fn finish_decodes(runtime: &mut WasmWidgetRuntime, renderer: NonNull<dyn Renderer>) {
    let deadline = Instant::now() + IMAGE_DECODE_COMPLETION_TIMEOUT;
    while runtime.has_pending_image_decodes() && Instant::now() < deadline {
        runtime
            .poll_deliveries_with_renderer(renderer)
            .expect("BUG: image decode delivery must not trap");
        std::thread::yield_now();
    }
    assert!(
        !runtime.has_pending_image_decodes(),
        "image decode did not complete within {IMAGE_DECODE_COMPLETION_TIMEOUT:?}"
    );
}

pub(super) fn ready_bitmap(runtime: &mut WasmWidgetRuntime) -> BitmapId {
    let id = runtime
        .call_export_i32("ready_id")
        .expect("BUG: the guest must export `ready_id`");
    u32::try_from(id)
        .ok()
        .and_then(BitmapId::from_ffi)
        .expect("the decode must report a bitmap, not drop it")
}
