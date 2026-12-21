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

//! The store imports number each request and hand it to the host's channel.

use std::sync::mpsc;

use bmc_ui::{DisplayShape, ViewportShape};
use bmc_wasm_runtime::{RuntimeConfig, RuntimeDisplayInfo, StoreRequest, WasmWidgetRuntime};

/// Minimal widget calling each store import once.
fn store_probe_wat() -> String {
    format!(
        r#"
    (module
      (import "env" "host_store_list" (func $list (result i32)))
      (import "env" "host_store_install" (func $install (param i32 i32) (result i32)))
      (import "env" "host_store_uninstall" (func $uninstall (param i32 i32) (result i32)))

      (memory (export "memory") 1)
      (data (i32.const 0) "widget-weather")

      (func (export "__bmc_sdk_init") (result i64)
        i64.const {protocol})

      (func (export "render") (param i32))

      (func (export "list") (result i32)
        call $list)

      (func (export "install") (result i32)
        i32.const 0
        i32.const 14
        call $install)

      (func (export "install_overlong") (result i32)
        i32.const 0
        i32.const {overlong}
        call $install)

      (func (export "uninstall") (result i32)
        i32.const 0
        i32.const 14
        call $uninstall))
    "#,
        protocol = bmc_wasm_protocol::version_pack(WasmWidgetRuntime::host_protocol_version()),
        overlong = bmc_wasm_runtime::MAX_STORE_PACKAGE_NAME_BYTES + 1,
    )
}

fn runtime(store_request_sender: Option<mpsc::SyncSender<StoreRequest>>) -> WasmWidgetRuntime {
    let wasm = wat::parse_str(store_probe_wat()).expect("BUG: probe WAT must parse");
    WasmWidgetRuntime::new(
        &wasm,
        480,
        480,
        ViewportShape::Rectangular,
        RuntimeDisplayInfo {
            width: 480,
            height: 480,
            shape: DisplayShape::Rectangular,
            dpi: 220,
        },
        chrono::Local::now().fixed_offset(),
        RuntimeConfig {
            store_request_sender,
            ..RuntimeConfig::default()
        },
    )
    .expect("BUG: the store probe instantiates")
}

#[test]
fn each_install_gets_an_id_of_its_own() {
    let (tx, rx) = mpsc::sync_channel(8);
    let mut runtime = runtime(Some(tx));

    let ids = [
        runtime.call_export_i32("install"),
        runtime.call_export_i32("install"),
    ];

    assert_eq!(ids, [Some(1), Some(2)]);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        vec![
            StoreRequest::Install {
                request_id: 1,
                package: "widget-weather".to_owned(),
            },
            StoreRequest::Install {
                request_id: 2,
                package: "widget-weather".to_owned(),
            },
        ]
    );
}

#[test]
fn uninstall_sends_a_store_request_with_a_fresh_id() {
    let (tx, rx) = mpsc::sync_channel(8);
    let mut runtime = runtime(Some(tx));

    let ids = [
        runtime.call_export_i32("install"),
        runtime.call_export_i32("uninstall"),
    ];

    assert_eq!(ids, [Some(1), Some(2)]);
    assert_eq!(
        rx.try_iter().last(),
        Some(StoreRequest::Uninstall {
            request_id: 2,
            package: "widget-weather".to_owned(),
        })
    );
}

#[test]
fn a_list_request_reaches_the_host() {
    let (tx, rx) = mpsc::sync_channel(8);
    let mut runtime = runtime(Some(tx));

    assert_eq!(runtime.call_export_i32("list"), Some(1));
    assert_eq!(rx.try_recv(), Ok(StoreRequest::ListInstallable));
}

#[test]
fn a_host_without_a_store_refuses_every_request() {
    let mut runtime = runtime(None);

    let answers = ["list", "install", "uninstall"].map(|export| runtime.call_export_i32(export));

    assert_eq!(
        answers,
        [Some(0); 3],
        "0 tells the guest no answer will come"
    );
}

#[test]
fn a_request_the_full_queue_cannot_take_is_refused() {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut runtime = runtime(Some(tx));

    let ids = [
        runtime.call_export_i32("install"),
        runtime.call_export_i32("install"),
    ];

    assert_eq!(ids, [Some(1), Some(0)], "the second finds the queue full");
    assert_eq!(rx.try_iter().count(), 1);
}

#[test]
fn an_install_naming_an_overlong_package_is_refused() {
    let (tx, rx) = mpsc::sync_channel(8);
    let mut runtime = runtime(Some(tx));

    assert_eq!(runtime.call_export_i32("install_overlong"), Some(0));
    assert_eq!(rx.try_iter().count(), 0, "nothing is queued");
}
