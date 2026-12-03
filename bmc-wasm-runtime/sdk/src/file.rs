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

//! Opening the stored file a file param names.

use bmc_wasm_protocol::FetchRequestId;

use crate::net::{Fetch, ResponseMethod};
use crate::params::typed::FileRef;
use crate::widget::{Receiver, RegisterError};

impl FileRef {
    /// Open the file this param names; `method` runs on `to` with the answer.
    ///
    /// A 200 carries the file's length, and the host keeps its bytes.
    /// Decode them with [`Picture::decode`](crate::picture::Picture::decode)
    /// and [`FetchResponse::body_ref`](crate::FetchResponse::body_ref)
    /// within the callback: the body is gone once it returns.
    /// A file over 4 MiB answers [`FetchOutcome::BodyTooLarge`](crate::FetchOutcome::BodyTooLarge).
    /// One the device no longer holds answers [`FetchOutcome::Refused`](crate::FetchOutcome::Refused):
    /// opening it again cannot help.
    ///
    /// The host refuses on the spot a file the params do not name,
    /// one a later params change removed, and an open past the fetch limit.
    /// Dropping the [`Fetch`] cancels the open.
    #[must_use = "dropping the `Fetch` cancels the open"]
    pub fn open<T: 'static, R: Receiver<T>>(
        &self,
        to: &R,
        method: ResponseMethod<T>,
    ) -> R::Out<Result<Fetch, RegisterError>> {
        to.__register(|target| {
            let hash = self.as_str();
            let wire = unsafe { host_file_open(hash.as_ptr(), crate::ffi_u32(hash.len())) };
            FetchRequestId::from_wire(wire)
                .map(|request_id| crate::net::await_host_kept(request_id, target, method))
                .ok_or(RegisterError::new(()))
        })
    }
}

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn host_file_open(hash_ptr: *const u8, hash_len: u32) -> u32;
}

#[cfg(test)]
mod tests {
    use crate::net::FetchResponse;
    use crate::params::typed::FileRef;
    use crate::wasm_test;
    use crate::widget::Part;

    struct Opener;

    /// Never runs: the open is refused before anything can answer it.
    fn on_opened(_opener: &mut Opener, _response: &FetchResponse) {}

    #[wasm_test]
    fn a_file_the_host_was_not_given_is_refused_on_the_spot() {
        let part = Part::new(Opener);
        let file = FileRef::from_hash("0".repeat(64));

        assert!(
            file.open(&part, on_opened).is_err(),
            "the test host names no files, so an open must be refused, not left pending"
        );
    }
}
