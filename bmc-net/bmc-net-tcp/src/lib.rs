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

//! Kernel TCP statistics (`TCP_INFO`) of a connected socket.
//!
//! [`TcpInfoSocket`] holds a duplicate of a socket's file descriptor and reads its [`TcpInfo`] on
//! demand. The duplicate keeps the statistics readable after the original stream has been consumed
//! by a wrapping layer (a TLS or noise codec, say), and a read can never target a recycled
//! descriptor number.
//!
//! A duplicate keeps the kernel socket alive: closing the original descriptor does not shut the
//! connection down while another one remains open. A read never fails because the connection
//! ended, since `TCP_INFO` is answered in every state, so drop the [`TcpInfoSocket`] when the
//! connection is torn down, or it holds the connection open forever.
//!
//! Only Linux provides `TCP_INFO` with this layout. Elsewhere on unix [`TcpInfoSocket::new`] fails
//! with [`std::io::ErrorKind::Unsupported`].

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod unsupported;

#[cfg(target_os = "linux")]
pub use linux::TcpInfoSocket;
#[cfg(not(target_os = "linux"))]
pub use unsupported::TcpInfoSocket;

/// Linux `struct tcp_info` as reported by `getsockopt(IPPROTO_TCP, TCP_INFO)` (see `man 7 tcp`).
///
/// Only the classic prefix is declared: it has been present since Linux 2.6 and never reordered, and
/// fields added by later kernels are simply not read. The layout is pinned by const assertions
/// against `libc::tcp_info` and by the literal kernel offsets in the tests.
///
/// It is declared by hand rather than reusing `libc::tcp_info` because the libc definition differs
/// per target (the musl one carries newer fields the gnu one lacks), so a zero field there is
/// ambiguous between "the kernel reported zero" and "the struct is longer than what the kernel
/// filled in".
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TcpInfo {
    pub tcpi_state: u8,
    pub tcpi_ca_state: u8,
    pub tcpi_retransmits: u8,
    pub tcpi_probes: u8,
    pub tcpi_backoff: u8,
    pub tcpi_options: u8,
    /// Packed `snd_wscale` (low 4 bits) and `rcv_wscale` (high 4 bits).
    pub tcpi_snd_rcv_wscale: u8,
    pub tcpi_rto: u32,
    pub tcpi_ato: u32,
    pub tcpi_snd_mss: u32,
    pub tcpi_rcv_mss: u32,
    pub tcpi_unacked: u32,
    pub tcpi_sacked: u32,
    pub tcpi_lost: u32,
    pub tcpi_retrans: u32,
    /// Always 0 since Linux 4.15, which removed FACK, older kernels still fill it.
    pub tcpi_fackets: u32,
    pub tcpi_last_data_sent: u32,
    /// Always 0, the kernel does not record it.
    pub tcpi_last_ack_sent: u32,
    pub tcpi_last_data_recv: u32,
    pub tcpi_last_ack_recv: u32,
    pub tcpi_pmtu: u32,
    pub tcpi_rcv_ssthresh: u32,
    /// Smoothed round trip time in microseconds.
    pub tcpi_rtt: u32,
    /// Mean deviation (not variance) of the round trip time in microseconds.
    pub tcpi_rttvar: u32,
    pub tcpi_snd_ssthresh: u32,
    pub tcpi_snd_cwnd: u32,
    pub tcpi_advmss: u32,
    pub tcpi_reordering: u32,
    pub tcpi_rcv_rtt: u32,
    pub tcpi_rcv_space: u32,
    pub tcpi_total_retrans: u32,
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use super::TcpInfo;

    #[test]
    fn layout_matches_the_kernel_abi() {
        let offsets = [
            (offset_of!(TcpInfo, tcpi_state), 0),
            (offset_of!(TcpInfo, tcpi_ca_state), 1),
            (offset_of!(TcpInfo, tcpi_retransmits), 2),
            (offset_of!(TcpInfo, tcpi_probes), 3),
            (offset_of!(TcpInfo, tcpi_backoff), 4),
            (offset_of!(TcpInfo, tcpi_options), 5),
            (offset_of!(TcpInfo, tcpi_snd_rcv_wscale), 6),
            (offset_of!(TcpInfo, tcpi_rto), 8),
            (offset_of!(TcpInfo, tcpi_ato), 12),
            (offset_of!(TcpInfo, tcpi_snd_mss), 16),
            (offset_of!(TcpInfo, tcpi_rcv_mss), 20),
            (offset_of!(TcpInfo, tcpi_unacked), 24),
            (offset_of!(TcpInfo, tcpi_sacked), 28),
            (offset_of!(TcpInfo, tcpi_lost), 32),
            (offset_of!(TcpInfo, tcpi_retrans), 36),
            (offset_of!(TcpInfo, tcpi_fackets), 40),
            (offset_of!(TcpInfo, tcpi_last_data_sent), 44),
            (offset_of!(TcpInfo, tcpi_last_ack_sent), 48),
            (offset_of!(TcpInfo, tcpi_last_data_recv), 52),
            (offset_of!(TcpInfo, tcpi_last_ack_recv), 56),
            (offset_of!(TcpInfo, tcpi_pmtu), 60),
            (offset_of!(TcpInfo, tcpi_rcv_ssthresh), 64),
            (offset_of!(TcpInfo, tcpi_rtt), 68),
            (offset_of!(TcpInfo, tcpi_rttvar), 72),
            (offset_of!(TcpInfo, tcpi_snd_ssthresh), 76),
            (offset_of!(TcpInfo, tcpi_snd_cwnd), 80),
            (offset_of!(TcpInfo, tcpi_advmss), 84),
            (offset_of!(TcpInfo, tcpi_reordering), 88),
            (offset_of!(TcpInfo, tcpi_rcv_rtt), 92),
            (offset_of!(TcpInfo, tcpi_rcv_space), 96),
            (offset_of!(TcpInfo, tcpi_total_retrans), 100),
        ];
        for (index, (actual, expected)) in offsets.into_iter().enumerate() {
            assert_eq!(actual, expected, "field #{index}");
        }
        assert_eq!(size_of::<TcpInfo>(), 104);
    }
}
