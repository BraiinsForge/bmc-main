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

#![cfg(target_os = "linux")]

use std::ptr::NonNull;
use std::time::{Duration, Instant};

use bmc_render::renderer::AssetTagState;
use bmc_render::renderer::prelude::*;
use bmc_render::renderer::test_support::ShapingRecorder;
use bmc_ui::BitmapId;
use chrono::Local;

use bmc_wasm_runtime::{
    DiskCache, InterceptedReply, RenderStatus, RuntimeConfig, TargetContents, WasmWidgetRuntime,
};

#[path = "common/asset_fixtures.rs"]
#[expect(
    dead_code,
    reason = "shared fixtures; this test needs only a few of them"
)]
mod asset_fixtures;
#[expect(dead_code, reason = "this binary needs none of the GL helpers")]
mod common;
use asset_fixtures::{one_px_png, wat_string_literal};

const PHOTO_TAG: &str = "photo";
const PHOTO_TREE_PTR: usize = 256;
const IMAGE_DECODE_COMPLETION_TIMEOUT: Duration = Duration::from_secs(2);

/// Whether the test widget exports `__on_bitmap_released`.
#[derive(Clone, Copy)]
enum ReleaseNotice {
    Exported,
    Missing,
}

/// A widget that decodes each fetched body into `photo` without saving it, and draws it.
/// With the notice exported, it counts the host's release notices and keeps the last released ID.
#[expect(
    clippy::too_many_lines,
    reason = "the whole widget ABI the tests drive reads as one WAT module"
)]
fn picture_widget_wat(notice: ReleaseNotice) -> String {
    let notice_export = match notice {
        ReleaseNotice::Exported => {
            r#"(func (export "__on_bitmap_released") (param $id i32)
        global.get $released_count
        i32.const 1
        i32.add
        global.set $released_count
        local.get $id
        global.set $released_id)"#
        }
        ReleaseNotice::Missing => "",
    };
    let tree = bmc_ui::encode(&bmc_ui::canvas(
        bmc_ui::PropsData::default(),
        [bmc_ui::Draw::bitmap_id(
            0.0,
            0.0,
            1.0,
            1.0,
            Some(photo_bitmap()),
        )],
    ));
    format!(
        r#"
    (module
      (import "env" "host_fetch"
        (func $host_fetch
          (param i32 i32 i32 i32 i32 i32 i32 i32 i32)
          (result i32)))
      (import "env" "host_fetch_response_body_ref"
        (func $host_fetch_response_body_ref (param i32) (result i32)))
      (import "env" "host_register_bitmap_fit_ref_unsaved"
        (func $fit_unsaved (param i32 i32 i32 i32 i32 i32) (result i32)))
      (import "env" "host_evict_prefix"
        (func $evict (param i32 i32) (result i32)))
      (import "env" "host_evict_all"
        (func $evict_all (result i32)))
      (import "env" "host_submit_tree"
        (func $submit_tree (param i32 i32 i32 i32)))

      (memory (export "memory") 1)
      (data (i32.const 0) "GEThttps://x.test/i")
      (data (i32.const 32) "{PHOTO_TAG}")
      (data (i32.const {tree_ptr}) "{tree}")

      (global $job (mut i32) (i32.const 0))
      (global $ready_id (mut i32) (i32.const 0))
      (global $dropped (mut i32) (i32.const 0))
      (global $released_count (mut i32) (i32.const 0))
      (global $released_id (mut i32) (i32.const 0))

      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})

      (func (export "__alloc") (param $len i32) (result i32)
        i32.const 1024)

      (func $fetch_photo
        i32.const 10000
        i32.const 0
        i32.const 3
        i32.const 3
        i32.const 16
        i32.const 0
        i32.const 0
        i32.const 0
        i32.const 0
        call $host_fetch
        call $host_fetch_response_body_ref
        drop)

      (func (export "init")
        call $fetch_photo)

      (func (export "refetch") (result i32)
        i32.const -1
        global.set $job
        i32.const -1
        global.set $ready_id
        call $fetch_photo
        i32.const 0)

      (func (export "__on_fetch_response")
        (param $request_id i32) (param i32) (param i32) (param i32)
        i32.const 32
        i32.const {tag_len}
        local.get $request_id
        i32.const 64
        i32.const 64
        i32.const 0
        call $fit_unsaved
        global.set $job)

      (func (export "__on_image_ready") (param $job i32) (param $bitmap_id i32)
        local.get $bitmap_id
        global.set $ready_id)

      (func (export "__on_image_dropped") (param $job i32)
        i32.const 1
        global.set $dropped)

      (func (export "render") (param i32)
        i32.const {tree_ptr}
        i32.const {tree_len}
        i32.const 64
        i32.const 64
        call $submit_tree)

      (func (export "evict") (result i32)
        i32.const 32
        i32.const {tag_len}
        call $evict)

      (func (export "evict_all") (result i32)
        call $evict_all)

      (func (export "job") (result i32) global.get $job)
      (func (export "ready_id") (result i32) global.get $ready_id)
      (func (export "dropped") (result i32) global.get $dropped)

      {notice_export}
      (func (export "released_count") (result i32) global.get $released_count)
      (func (export "released_id") (result i32) global.get $released_id))
    "#,
        tag_len = PHOTO_TAG.len(),
        tree_ptr = PHOTO_TREE_PTR,
        tree_len = tree.len(),
        tree = wat_string_literal(&tree),
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
    )
}

/// The ID `render` draws: a fresh runtime gives the first bitmap ID 1.
fn photo_bitmap() -> BitmapId {
    BitmapId::from_ffi(1).expect("BUG: 1 is a valid bitmap id")
}

/// A runtime whose widget has started decoding the fetched `body`.
fn delivered_runtime_with(body: Vec<u8>, asset_cache: Option<DiskCache>) -> WasmWidgetRuntime {
    delivered_runtime_with_notice(body, asset_cache, ReleaseNotice::Exported)
}

fn delivered_runtime_with_notice(
    body: Vec<u8>,
    asset_cache: Option<DiskCache>,
    notice: ReleaseNotice,
) -> WasmWidgetRuntime {
    let wasm = wat::parse_str(picture_widget_wat(notice)).expect("BUG: picture WAT must parse");
    let mut runtime = WasmWidgetRuntime::new(
        &wasm,
        64,
        64,
        bmc_ui::ViewportShape::Rectangular,
        common::test_display(64, 64),
        Local::now().fixed_offset(),
        RuntimeConfig {
            fetch_interceptor: Some(Box::new(move |_method, _url| {
                Some(InterceptedReply::new(200, body.clone()))
            })),
            asset_cache,
            ..RuntimeConfig::default()
        },
    )
    .expect("BUG: runtime must construct");
    runtime.set_time(Local::now().fixed_offset(), 1);
    runtime
        .poll_deliveries()
        .expect("BUG: fetch body delivery must not trap");
    runtime
}

fn recorder() -> ShapingRecorder {
    ShapingRecorder::new(64.0, 64.0)
}

fn recorder_ptr(recorder: &mut ShapingRecorder) -> NonNull<dyn Renderer> {
    let raw: *mut dyn Renderer = std::ptr::addr_of_mut!(*recorder);
    NonNull::new(raw).expect("BUG: addr_of_mut! cannot produce null")
}

fn finish_decodes(runtime: &mut WasmWidgetRuntime, renderer: NonNull<dyn Renderer>) {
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

fn ready_bitmap(runtime: &mut WasmWidgetRuntime) -> BitmapId {
    runtime
        .call_export_i32("ready_id")
        .and_then(|id| BitmapId::from_ffi(u32::try_from(id).ok()?))
        .expect("BUG: the decode must report a bitmap")
}

fn photo_tag(runtime: &WasmWidgetRuntime) -> String {
    format!("{}:{PHOTO_TAG}", runtime.asset_namespace())
}

#[test]
fn an_unsaved_decode_writes_nothing_to_flash() {
    let cache_dir = tempfile::tempdir().expect("BUG: cache tempdir must construct");
    let cache = DiskCache::new(cache_dir.path().to_path_buf(), 1_048_576);
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), Some(cache.clone()));
    let mut recorder = recorder();

    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    ready_bitmap(&mut runtime);

    assert!(
        cache.get(PHOTO_TAG).is_none(),
        "a frequently refreshed picture must not wear the flash"
    );
}

fn flush(runtime: &mut WasmWidgetRuntime, recorder: &mut ShapingRecorder) {
    runtime
        .poll_deliveries_with_renderer(recorder_ptr(recorder))
        .expect("BUG: a lifecycle flush must not trap");
}

fn render(runtime: &mut WasmWidgetRuntime, recorder: &mut ShapingRecorder) -> RenderStatus {
    runtime
        .with_renderer(recorder_ptr(recorder), |runtime| {
            runtime.render(16, TargetContents::Cleared)
        })
        .expect("BUG: a render must complete")
}

fn released(runtime: &mut WasmWidgetRuntime) -> (Option<i32>, Option<i32>) {
    (
        runtime.call_export_i32("released_count"),
        runtime.call_export_i32("released_id"),
    )
}

#[test]
fn sleep_releases_an_unsaved_picture_and_tells_the_widget() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let bitmap = ready_bitmap(&mut runtime);

    runtime.notify_dormant();
    flush(&mut runtime, &mut recorder);

    assert_eq!(
        (
            recorder.bitmap_tag_state(&photo_tag(&runtime)),
            released(&mut runtime)
        ),
        (
            AssetTagState::Suspended(bitmap),
            (Some(1), i32::try_from(bitmap.to_ffi()).ok())
        ),
        "the texture goes, the reservation stays so the ID draws no other bitmap, and the widget hears which one"
    );
}

#[test]
fn a_released_id_is_not_handed_to_the_next_bitmap() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let bitmap = ready_bitmap(&mut runtime);

    runtime.notify_dormant();
    flush(&mut runtime, &mut recorder);
    let next = recorder
        .register_bitmap_rgba("next", &[0, 0, 255, 255], 1, 1)
        .expect("BUG: a 1x1 bitmap registers on the recorder");

    assert_ne!(
        next, bitmap,
        "a stale Picture would draw the next bitmap if sleep freed its ID"
    );
}

#[test]
fn sleep_then_wake_releases_nothing() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let bitmap = ready_bitmap(&mut runtime);

    runtime.notify_dormant();
    runtime.notify_wake();
    flush(&mut runtime, &mut recorder);

    assert_eq!(
        (
            recorder.bitmap_tag_state(&photo_tag(&runtime)),
            runtime.call_export_i32("released_count")
        ),
        (AssetTagState::Resident(bitmap), Some(0)),
        "the coalesced edges never left the screen, so the picture keeps drawing"
    );
}

#[test]
fn a_released_picture_draws_nothing_and_is_announced_once() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let bitmap = ready_bitmap(&mut runtime);
    assert_eq!(
        bitmap,
        photo_bitmap(),
        "BUG: render must draw the decoded picture"
    );

    runtime.notify_dormant();
    flush(&mut runtime, &mut recorder);
    runtime.notify_wake();
    flush(&mut runtime, &mut recorder);
    let status = render(&mut runtime, &mut recorder);
    let after_draw = recorder.bitmap_tag_state(&photo_tag(&runtime));
    runtime.notify_dormant();
    flush(&mut runtime, &mut recorder);

    assert_eq!(
        (
            status,
            after_draw,
            runtime.call_export_i32("released_count")
        ),
        (RenderStatus::Ok, AssetTagState::Suspended(bitmap), Some(1)),
        "a draw of the released ID shows nothing, and the next sleep has nothing new to announce"
    );
}

#[test]
fn a_widget_without_the_notice_still_sleeps_and_wakes() {
    let mut runtime =
        delivered_runtime_with_notice(one_px_png([0, 255, 0, 255]), None, ReleaseNotice::Missing);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let bitmap = ready_bitmap(&mut runtime);

    runtime.notify_dormant();
    flush(&mut runtime, &mut recorder);
    runtime.notify_wake();
    flush(&mut runtime, &mut recorder);

    assert_eq!(
        recorder.bitmap_tag_state(&photo_tag(&runtime)),
        AssetTagState::Suspended(bitmap),
        "the notice is optional; its absence must neither trap nor keep the texture"
    );
}

#[test]
fn a_second_unsaved_decode_may_replace_the_picture_on_its_tag() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    runtime.call_export_i32("refetch");
    runtime
        .poll_deliveries()
        .expect("BUG: fetch body delivery must not trap");
    let job = runtime.call_export_i32("job");
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let ready = runtime.call_export_i32("ready_id");

    assert!(
        job.is_some_and(|job| job > 0) && ready.is_some_and(|id| id > 0),
        "an unsaved picture may replace another on its tag, so the decode must start and land; job {job:?}, bitmap {ready:?}"
    );
}

#[test]
fn an_unsaved_decode_landing_while_dormant_uploads_nothing() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();

    runtime.notify_dormant();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    assert_eq!(
        (
            recorder.bitmap_tag_state(&photo_tag(&runtime)),
            runtime.call_export_i32("dropped")
        ),
        (AssetTagState::Unknown, Some(1)),
        "the widget hears its decode was dropped, so nothing would ever free an upload"
    );
}

#[test]
fn an_eviction_outside_a_render_scope_does_not_trap() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);

    assert_eq!(
        runtime.call_export_i32("evict"),
        Some(0),
        "a widget drops its picture in on_params_update, where no renderer is parked"
    );
}

#[test]
fn an_eviction_in_a_render_scope_frees_the_texture_at_once() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    runtime.with_renderer(recorder_ptr(&mut recorder), |runtime| {
        runtime.call_export_i32("evict")
    });

    assert_eq!(
        recorder.bitmap_tag_state(&photo_tag(&runtime)),
        AssetTagState::Unknown,
        "a picture dropped in on_sleep must be gone before the widget sleeps"
    );
}

#[test]
fn a_deferred_eviction_frees_the_texture_at_the_next_render_scope() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    runtime.call_export_i32("evict");
    runtime.with_renderer(recorder_ptr(&mut recorder), |_| ());

    assert_eq!(
        recorder.bitmap_tag_state(&photo_tag(&runtime)),
        AssetTagState::Unknown,
        "a picture dropped without a renderer must still be freed"
    );
}

#[test]
fn evicting_everything_outside_a_render_scope_does_not_trap() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);

    assert_eq!(
        runtime.call_export_i32("evict_all"),
        Some(0),
        "a widget may reset its assets in on_params_update, where no renderer is parked"
    );
}

#[test]
fn evicting_everything_outside_a_render_scope_frees_the_texture_at_the_next_one() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    runtime.call_export_i32("evict_all");
    runtime.with_renderer(recorder_ptr(&mut recorder), |_| ());

    assert_eq!(
        recorder.bitmap_tag_state(&photo_tag(&runtime)),
        AssetTagState::Unknown,
        "assets evicted without a renderer must still be freed"
    );
}

#[test]
fn a_deferred_eviction_spares_what_the_next_scope_uploads_under_its_tag() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();

    let deadline = Instant::now() + IMAGE_DECODE_COMPLETION_TIMEOUT;
    while !runtime.has_completed_image_decodes_for_test() && Instant::now() < deadline {
        runtime
            .poll_deliveries()
            .expect("BUG: rendererless image delivery must not trap");
        std::thread::yield_now();
    }
    assert!(
        runtime.has_completed_image_decodes_for_test(),
        "the decode must be ready to upload as the scope opens"
    );
    runtime.call_export_i32("evict");
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    assert_ne!(
        recorder.bitmap_tag_state(&photo_tag(&runtime)),
        AssetTagState::Unknown,
        "a slot evicted and set again between scopes must keep its new picture"
    );
}

#[test]
fn a_deferred_eviction_asks_the_host_for_a_render_scope() {
    let mut runtime = delivered_runtime_with(one_px_png([0, 255, 0, 255]), None);
    let mut recorder = recorder();
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    let idle = (
        runtime.has_staged_renderer_delivery(),
        runtime.has_pending_io(),
    );

    runtime.call_export_i32("evict");

    assert_eq!(
        (
            idle,
            (
                runtime.has_staged_renderer_delivery(),
                runtime.has_pending_io()
            )
        ),
        ((false, false), (true, true)),
        "an idle widget renders no frame, so the host must open a scope and wake for the eviction alone"
    );
}
