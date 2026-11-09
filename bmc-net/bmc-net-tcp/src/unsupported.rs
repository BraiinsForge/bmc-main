// Copyright (C) 2026  Braiins Systems s.r.o.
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

use std::convert::Infallible;
use std::io;
use std::os::fd::AsFd;

use crate::TcpInfo;

/// Placeholder for platforms without Linux `TCP_INFO`; it can never be constructed.
#[derive(Debug)]
pub struct TcpInfoSocket(Infallible);

impl TcpInfoSocket {
    /// Always fails with [`io::ErrorKind::Unsupported`].
    pub fn new(_socket: &impl AsFd) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "TCP_INFO statistics are only available on Linux",
        ))
    }

    /// Unreachable: no [`TcpInfoSocket`] exists on this platform.
    pub fn read(&self) -> io::Result<TcpInfo> {
        match self.0 {}
    }
}
