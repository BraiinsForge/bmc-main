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

//! A fetched package reaches the host's store channel from the fetch's callback.

#![cfg(all(target_os = "linux", feature = "testing"))]

use std::sync::mpsc;

use chrono::Local;

use bmc_wasm_runtime::{
    InterceptedReply, RuntimeConfig, RuntimeDisplayInfo, StoreRequest, WasmWidgetRuntime,
};
use bmc_widget_protocol::PackageFile;

/// A widget that fetches with its body kept on the host and installs it from the callback,
/// or, when `keep` is false, lets the body reach guest memory first.
fn install_fetched_wat(keep: bool) -> String {
    let retain = if keep {
        "global.get $fetch call $host_fetch_response_body_ref drop"
    } else {
        "nop"
    };
    format!(
        r#"
    (module
      (import "env" "host_fetch"
        (func $host_fetch
          (param i32 i32 i32 i32 i32 i32 i32 i32 i32)
          (result i32)))
      (import "env" "host_fetch_response_body_ref"
        (func $host_fetch_response_body_ref (param i32) (result i32)))
      (import "env" "host_store_install_fetched"
        (func $install_fetched (param i32) (result i32)))

      (memory (export "memory") 1)
      (data (i32.const 0) "GEThttps://x.test/w.nar")

      (global $fetch (mut i32) (i32.const 0))
      (global $install (mut i32) (i32.const -1))

      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})

      (func (export "__alloc") (param i32) (result i32)
        i32.const 1024)

      (func (export "init")
        i32.const 10000
        i32.const 0
        i32.const 3
        i32.const 3
        i32.const 20
        i32.const 0
        i32.const 0
        i32.const 0
        i32.const 0
        call $host_fetch
        global.set $fetch
        {retain})

      (func (export "__on_fetch_response") (param i32 i32 i32 i32)
        global.get $fetch
        call $install_fetched
        global.set $install)

      (func (export "render") (param i32))

      (func (export "install") (result i32) global.get $install))
    "#,
        protocol = bmc_wasm_protocol::version_pack(bmc_wasm_protocol::PROTOCOL_VERSION),
    )
}

fn runtime(keep: bool, store: Option<mpsc::SyncSender<StoreRequest>>) -> WasmWidgetRuntime {
    let wasm = wat::parse_str(install_fetched_wat(keep)).expect("BUG: the WAT parses");
    let mut runtime = WasmWidgetRuntime::new(
        &wasm,
        64,
        64,
        bmc_ui::ViewportShape::Rectangular,
        RuntimeDisplayInfo {
            width: 64,
            height: 64,
            shape: bmc_ui::DisplayShape::Rectangular,
            dpi: 1,
        },
        Local::now().fixed_offset(),
        RuntimeConfig {
            fetch_interceptor: Some(Box::new(|_method, _url| {
                Some(InterceptedReply::new(200, b"nar bytes".to_vec()))
            })),
            store_request_sender: store,
            ..RuntimeConfig::default()
        },
    )
    .expect("BUG: the runtime constructs");
    runtime.set_time(Local::now().fixed_offset(), 1);
    runtime
        .poll_deliveries()
        .expect("BUG: the fetch callback does not trap");
    runtime
}

#[test]
fn a_kept_body_reaches_the_store_as_a_package_file() {
    let (tx, rx) = mpsc::sync_channel(8);

    let mut runtime = runtime(true, Some(tx));

    assert_eq!(runtime.call_export_i32("install"), Some(1));
    assert_eq!(
        rx.try_recv(),
        Ok(StoreRequest::InstallFile {
            request_id: 1,
            package: PackageFile(b"nar bytes".to_vec()),
        })
    );
}

#[test]
fn a_body_the_host_did_not_keep_is_refused() {
    let (tx, rx) = mpsc::sync_channel(8);

    let mut runtime = runtime(false, Some(tx));

    assert_eq!(runtime.call_export_i32("install"), Some(0));
    assert!(rx.try_recv().is_err(), "nothing reaches the store");
}

#[test]
fn a_host_without_a_store_refuses_a_fetched_package() {
    let mut runtime = runtime(true, None);

    assert_eq!(runtime.call_export_i32("install"), Some(0));
}
