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

//! A widget opens the stored files its params name, and only those.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bmc_wasm_protocol::FetchOutcome;
use bmc_widget_manifest::{FileHash, MAX_FILE_BYTES};
use chrono::Local;

use bmc_wasm_runtime::{DiskCache, RuntimeConfig, RuntimeResourceLimits, WasmWidgetRuntime};

#[path = "common/asset_fixtures.rs"]
#[expect(
    dead_code,
    reason = "shared fixtures; this test needs only one of them"
)]
mod asset_fixtures;
#[expect(
    dead_code,
    reason = "shared helpers; this test needs only the display fixture, not headless GL"
)]
mod common;
#[path = "common/picture_decode.rs"]
mod picture_decode;
use asset_fixtures::one_px_png;
use picture_decode::{finish_decodes, ready_bitmap, recorder, recorder_ptr};

const PHOTO_TAG: &str = "photo";
/// Any valid id: the runtime trusts the files map, not the bytes, to name a file.
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SETTLE_TIMEOUT: Duration = Duration::from_secs(2);

/// A widget that opens `HASH` in `init` and decodes a 200 into `photo` without saving it.
/// After `probe_first`, it reads the body's dimensions before the decode;
/// after `save_first`, it asks for a saved decode before the unsaved one.
fn file_widget_wat() -> String {
    format!(
        r#"
    (module
      (import "env" "host_file_open" (func $file_open (param i32 i32) (result i32)))
      (import "env" "host_register_bitmap_fit_ref_unsaved"
        (func $fit_unsaved (param i32 i32 i32 i32 i32 i32) (result i32)))
      (import "env" "host_register_bitmap_fit_ref"
        (func $fit_saved (param i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))
      (import "env" "host_image_dimensions_ref"
        (func $image_dimensions (param i32 i32) (result i64)))

      (memory (export "memory") 1)
      (data (i32.const 0) "{HASH}")
      (data (i32.const 64) "{PHOTO_TAG}")

      (global $opened (mut i32) (i32.const 0))
      (global $answered (mut i32) (i32.const 0))
      (global $status (mut i32) (i32.const 0))
      (global $len (mut i32) (i32.const 0))
      (global $ready_id (mut i32) (i32.const 0))
      (global $probe (mut i32) (i32.const 0))
      (global $dimensions (mut i64) (i64.const -1))
      (global $save (mut i32) (i32.const 0))
      (global $saved_job (mut i32) (i32.const -1))

      (func (export "__bmc_sdk_init") (result i64) i64.const {protocol})
      (func (export "__alloc") (param i32) (result i32) i32.const 1024)

      (func $open (result i32)
        i32.const 0
        i32.const 64
        call $file_open)
      (func (export "init") call $open global.set $opened)
      (func (export "reopen") (result i32) call $open)

      (func (export "__on_fetch_response")
        (param $request_id i32) (param $status i32) (param i32) (param $len i32)
        i32.const 1
        global.set $answered
        local.get $status
        global.set $status
        local.get $len
        global.set $len
        local.get $status
        i32.const 200
        i32.ne
        if
          return
        end
        global.get $probe
        if
          local.get $request_id
          i32.const 2048
          call $image_dimensions
          global.set $dimensions
        end
        global.get $save
        if
          i32.const 64
          i32.const {tag_len}
          local.get $request_id
          i32.const 64
          i32.const 64
          i32.const 0
          i32.const 0
          i32.const 0
          call $fit_saved
          global.set $saved_job
        end
        i32.const 64
        i32.const {tag_len}
        local.get $request_id
        i32.const 64
        i32.const 64
        i32.const 0
        call $fit_unsaved
        drop)

      (func (export "__on_image_ready") (param i32) (param $bitmap_id i32)
        local.get $bitmap_id
        global.set $ready_id)
      (func (export "__on_image_dropped") (param i32))
      (func (export "render") (param i32))

      (func (export "opened") (result i32) global.get $opened)
      (func (export "answered") (result i32) global.get $answered)
      (func (export "status") (result i32) global.get $status)
      (func (export "len") (result i32) global.get $len)
      (func (export "ready_id") (result i32) global.get $ready_id)
      (func (export "probe_first") (result i32) i32.const 1 global.set $probe i32.const 1)
      (func (export "save_first") (result i32) i32.const 1 global.set $save i32.const 1)
      (func (export "saved_job") (result i32) global.get $saved_job)
      (func (export "dimensions") (result i64) global.get $dimensions))
    "#,
        tag_len = PHOTO_TAG.len(),
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
    )
}

fn hash() -> FileHash {
    FileHash::parse(HASH).expect("BUG: HASH is 64 lowercase hex digits")
}

fn runtime_with(config: RuntimeConfig) -> WasmWidgetRuntime {
    let wasm = wat::parse_str(file_widget_wat()).expect("BUG: file WAT must parse");
    let mut runtime = WasmWidgetRuntime::new(
        &wasm,
        64,
        64,
        bmc_ui::ViewportShape::Rectangular,
        common::test_display(64, 64),
        Local::now().fixed_offset(),
        config,
    )
    .expect("BUG: runtime must construct");
    runtime.set_time(Local::now().fixed_offset(), 1);
    runtime
}

fn files_naming(path: &Path) -> HashMap<FileHash, PathBuf> {
    HashMap::from([(hash(), path.to_path_buf())])
}

/// A runtime whose widget opened `HASH`, which names `path`.
fn opened(path: &Path, asset_cache: Option<DiskCache>) -> WasmWidgetRuntime {
    runtime_with(RuntimeConfig {
        files: files_naming(path),
        asset_cache,
        ..RuntimeConfig::default()
    })
}

/// A runtime whose widget opened a one-pixel picture written to `path`.
fn opened_picture(path: &Path, asset_cache: Option<DiskCache>) -> WasmWidgetRuntime {
    std::fs::write(path, one_px_png([0, 255, 0, 255])).expect("BUG: tempdir is writable");
    opened(path, asset_cache)
}

fn answered(runtime: &mut WasmWidgetRuntime) -> bool {
    runtime.call_export_i32("answered") == Some(1)
}

/// The status of the guest's last answer, as the host sent it. Read it only once `answered`.
fn status(runtime: &mut WasmWidgetRuntime) -> u32 {
    let status = runtime
        .call_export_i32("status")
        .expect("BUG: the WAT exports status");
    u32::from_ne_bytes(status.to_ne_bytes())
}

fn settle_open(runtime: &mut WasmWidgetRuntime) {
    let deadline = Instant::now() + SETTLE_TIMEOUT;
    while !answered(runtime) && Instant::now() < deadline {
        runtime
            .poll_deliveries()
            .expect("BUG: the open's delivery must not trap");
        std::thread::yield_now();
    }
    assert!(
        answered(runtime),
        "the open did not settle within {SETTLE_TIMEOUT:?}"
    );
}

#[test]
fn a_file_the_params_do_not_name_is_refused() {
    let mut runtime = runtime_with(RuntimeConfig::default());

    assert_eq!(
        runtime.call_export_i32("opened"),
        Some(0),
        "a widget must open only what the operator picked for it"
    );
}

#[test]
fn an_opened_file_decodes_without_writing_the_cache() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let cache = DiskCache::new(dir.path().join("cache"), 1_048_576);
    let mut runtime = opened_picture(&dir.path().join("picture"), Some(cache.clone()));
    runtime
        .call_export_i32("probe_first")
        .expect("BUG: the WAT exports probe_first");
    let mut recorder = recorder();

    settle_open(&mut runtime);
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    assert_eq!(
        runtime.call_export_i64("dimensions"),
        Some((1_i64 << 32) | 1),
        "the probe must read the stored file's header"
    );
    ready_bitmap(&mut runtime);

    assert!(
        cache.get(PHOTO_TAG).is_none(),
        "the stored upload is the durable copy; caching it again only wears the flash"
    );
}

#[test]
fn a_saved_decode_of_an_opened_file_is_refused_and_leaves_the_body_to_decode_unsaved() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let cache = DiskCache::new(dir.path().join("cache"), 1_048_576);
    let mut runtime = opened_picture(&dir.path().join("picture"), Some(cache.clone()));
    runtime
        .call_export_i32("save_first")
        .expect("BUG: the WAT exports save_first");
    let mut recorder = recorder();

    settle_open(&mut runtime);
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    assert_eq!(
        runtime.call_export_i32("saved_job"),
        Some(0),
        "the stored upload is the durable copy; saving its decode too would only wear the flash"
    );
    ready_bitmap(&mut runtime);
    assert!(cache.get(PHOTO_TAG).is_none());
}

#[test]
fn a_file_of_exactly_the_cap_opens_and_decodes() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let path = dir.path().join("picture");
    std::fs::write(&path, one_px_png([0, 255, 0, 255])).expect("BUG: tempdir is writable");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| {
            file.set_len(u64::try_from(MAX_FILE_BYTES).expect("BUG: a usize fits a u64"))
        })
        .expect("BUG: the picture can be padded in tempdir");
    let mut runtime = opened(&path, None);
    let mut recorder = recorder();

    settle_open(&mut runtime);

    assert_eq!(
        (
            status(&mut runtime),
            runtime.call_export_i32("len").map(i64::from)
        ),
        (200, i64::try_from(MAX_FILE_BYTES).ok()),
        "the largest file an upload may store must still open"
    );
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));
    ready_bitmap(&mut runtime);
}

#[test]
fn a_file_over_the_cap_settles_as_too_large() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let path = dir.path().join("huge");
    std::fs::File::create(&path)
        .and_then(|file| {
            file.set_len(u64::try_from(MAX_FILE_BYTES + 1).expect("BUG: a usize fits a u64"))
        })
        .expect("BUG: a sparse file can be made in tempdir");
    let mut runtime = opened(&path, None);

    settle_open(&mut runtime);

    assert_eq!(
        status(&mut runtime),
        FetchOutcome::BodyTooLarge.to_wire(),
        "a file larger than any upload must not reach the widget"
    );
}

#[test]
fn an_open_past_the_fetch_limit_is_refused() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let path = dir.path().join("picture");
    std::fs::write(&path, one_px_png([0, 255, 0, 255])).expect("BUG: tempdir is writable");
    let mut runtime = runtime_with(RuntimeConfig {
        files: files_naming(&path),
        resource_limits: RuntimeResourceLimits {
            max_fetches: 1,
            ..RuntimeResourceLimits::default()
        },
        ..RuntimeConfig::default()
    });

    assert_eq!(
        runtime.call_export_i32("reopen"),
        Some(0),
        "an open holds a fetch slot until it is delivered, or a widget could start opens without bound"
    );
}

#[test]
fn a_named_file_that_cannot_be_opened_settles_as_refused() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let mut runtime = opened(&dir.path().join("collected"), None);

    settle_open(&mut runtime);

    assert_eq!(
        (status(&mut runtime), runtime.call_export_i32("len")),
        (FetchOutcome::Refused.to_wire(), Some(0)),
        "a file collected before the open is gone for good: it settles refused, so the widget does not retry, and with no body"
    );
}

#[test]
fn a_file_deleted_after_its_open_still_decodes() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let path = dir.path().join("picture");
    let mut runtime = opened_picture(&path, None);
    let mut recorder = recorder();
    let deadline = Instant::now() + SETTLE_TIMEOUT;
    while runtime.has_pending_fetches() && Instant::now() < deadline {
        runtime.stage_deliveries();
        std::thread::yield_now();
    }
    assert!(
        !runtime.has_pending_fetches(),
        "the open did not settle within {SETTLE_TIMEOUT:?}"
    );

    std::fs::remove_file(&path).expect("BUG: the picture exists");
    settle_open(&mut runtime);
    finish_decodes(&mut runtime, recorder_ptr(&mut recorder));

    ready_bitmap(&mut runtime);
}

#[test]
fn a_file_left_out_of_the_next_delivery_is_refused() {
    let dir = tempfile::tempdir().expect("BUG: tempdir must construct");
    let mut runtime = opened_picture(&dir.path().join("picture"), None);
    assert_ne!(
        runtime.call_export_i32("reopen"),
        Some(0),
        "BUG: the named file must open"
    );

    runtime.set_files(HashMap::new());

    assert_eq!(
        runtime.call_export_i32("reopen"),
        Some(0),
        "a picture the operator removed must not open again"
    );
}
