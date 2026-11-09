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

use std::io;
use std::mem::offset_of;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};

use crate::TcpInfo;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the 104-byte prefix fits socklen_t"
)]
const TCP_INFO_LEN: libc::socklen_t = size_of::<TcpInfo>() as libc::socklen_t;

macro_rules! assert_same_offsets {
    ($($field:ident),+ $(,)?) => {
        const _: () = {
            $(assert!(offset_of!(TcpInfo, $field) == offset_of!(libc::tcp_info, $field));)+
        };
    };
}

assert_same_offsets!(
    tcpi_state,
    tcpi_ca_state,
    tcpi_retransmits,
    tcpi_probes,
    tcpi_backoff,
    tcpi_options,
    tcpi_snd_rcv_wscale,
    tcpi_rto,
    tcpi_ato,
    tcpi_snd_mss,
    tcpi_rcv_mss,
    tcpi_unacked,
    tcpi_sacked,
    tcpi_lost,
    tcpi_retrans,
    tcpi_fackets,
    tcpi_last_data_sent,
    tcpi_last_ack_sent,
    tcpi_last_data_recv,
    tcpi_last_ack_recv,
    tcpi_pmtu,
    tcpi_rcv_ssthresh,
    tcpi_rtt,
    tcpi_rttvar,
    tcpi_snd_ssthresh,
    tcpi_snd_cwnd,
    tcpi_advmss,
    tcpi_reordering,
    tcpi_rcv_rtt,
    tcpi_rcv_space,
    tcpi_total_retrans,
);

const _: () = assert!(
    size_of::<TcpInfo>() == offset_of!(libc::tcp_info, tcpi_total_retrans) + size_of::<u32>()
);

/// A connected socket's descriptor, duplicated so its TCP statistics stay readable independently of
/// the original stream. Dropping it closes the duplicate.
#[derive(Debug)]
pub struct TcpInfoSocket(OwnedFd);

impl TcpInfoSocket {
    /// Duplicates `socket`'s descriptor so [`read`](Self::read) can query it later.
    pub fn new(socket: &impl AsFd) -> io::Result<Self> {
        Ok(Self(socket.as_fd().try_clone_to_owned()?))
    }

    /// Reads the current kernel TCP statistics of the socket.
    ///
    /// Fails if the running kernel's `struct tcp_info` is shorter than [`TcpInfo`]: the fields it did
    /// not fill would read as zero, indistinguishable from a genuine zero.
    pub fn read(&self) -> io::Result<TcpInfo> {
        let mut info = TcpInfo::default();
        let mut len = TCP_INFO_LEN;
        // SAFETY: `info` is a `#[repr(C)]`, all-integer struct of `len` bytes matching the kernel
        // layout, so any bytes the kernel writes form a valid value; `getsockopt` writes at most `len`
        // bytes (including the padding byte at offset 7, which newer kernels use for bitfields) and
        // updates `len` in place.
        let ret = unsafe {
            libc::getsockopt(
                self.0.as_raw_fd(),
                libc::IPPROTO_TCP,
                libc::TCP_INFO,
                (&raw mut info).cast::<libc::c_void>(),
                &raw mut len,
            )
        };
        if ret != 0 {
            return Err(io::Error::last_os_error());
        }
        if len < TCP_INFO_LEN {
            return Err(io::Error::other(format!(
                "kernel filled {len} of {TCP_INFO_LEN} bytes of tcp_info"
            )));
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::os::unix::net::UnixDatagram;

    use super::TcpInfoSocket;

    const TCP_ESTABLISHED: u8 = 1;

    fn loopback_pair() -> io::Result<(TcpStream, TcpStream)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let client = TcpStream::connect(listener.local_addr()?)?;
        let (server, _) = listener.accept()?;
        Ok((client, server))
    }

    #[test]
    fn reads_an_established_connection() -> io::Result<()> {
        let (client, _server) = loopback_pair()?;
        let info = TcpInfoSocket::new(&client)?.read()?;
        assert_eq!(info.tcpi_state, TCP_ESTABLISHED);
        assert!(info.tcpi_snd_mss > 0);
        assert!(info.tcpi_snd_cwnd > 0);
        assert_eq!(info.tcpi_total_retrans, 0);
        Ok(())
    }

    #[test]
    fn keeps_the_connection_after_the_original_stream_is_dropped() -> io::Result<()> {
        let (client, _server) = loopback_pair()?;
        let socket = TcpInfoSocket::new(&client)?;
        drop(client);
        assert_eq!(socket.read()?.tcpi_state, TCP_ESTABLISHED);
        Ok(())
    }

    #[test]
    fn rejects_a_non_tcp_socket() -> io::Result<()> {
        let unix = UnixDatagram::unbound()?;
        assert!(TcpInfoSocket::new(&unix)?.read().is_err());
        Ok(())
    }
}
