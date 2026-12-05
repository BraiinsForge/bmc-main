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

use bmc_wasm_protocol::FetchRequestId;

use super::{FetchRequest, FetchResponse, FetchResponseBody, ResponseBodyDelivery};
use crate::wasm_test;

fn response(body: FetchResponseBody) -> FetchResponse {
    FetchResponse {
        status: 200,
        request_id: FetchRequestId::from_wire(1).expect("BUG: one is a valid request ID"),
        body,
    }
}

#[wasm_test]
fn guest_body_remains_available_as_text() {
    let response = response(FetchResponseBody::Guest(b"hello".to_vec()));

    assert_eq!(response.text(), Some("hello"));
}

#[wasm_test]
fn host_body_request_opts_out_of_guest_delivery() {
    let request = FetchRequest::get("https://example.com").host_body();

    assert_eq!(request.body_delivery, ResponseBodyDelivery::Host);
}

#[wasm_test]
#[should_panic(expected = "BUG: a host-owned fetch body cannot be parsed as guest JSON")]
fn host_body_is_not_reinterpreted_as_empty_json() {
    let response = response(FetchResponseBody::Host { len: 5 });

    let _ = response.json_body();
}

#[wasm_test]
fn host_body_is_not_reinterpreted_as_empty_text() {
    let response = response(FetchResponseBody::Host { len: 5 });

    assert_eq!(response.text(), None);
    assert_eq!(
        response.body_ref().map(|body| body.request_id.to_wire()),
        Some(1)
    );
}
