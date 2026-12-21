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

//! Widget requests to browse the device's catalogue and install or uninstall widgets.

/// One store request the runtime publishes on the host-side channel.
/// The longest package name an install may give; longer is refused before it is read.
/// Well over the longest widget package, `widget-custom_` and a 64-byte widget name.
pub const MAX_STORE_PACKAGE_NAME_BYTES: u32 = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreRequest {
    ListInstallable,
    Install {
        request_id: u32,
        package: String,
    },
    /// A widget package archive a fetch brought in.
    InstallFile {
        request_id: u32,
        package: bmc_widget_protocol::PackageFile,
    },
    Uninstall {
        request_id: u32,
        package: String,
    },
}
