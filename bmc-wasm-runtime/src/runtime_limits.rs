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

//! Per-runtime limits for host-side resources spawned on behalf of a widget.

use std::num::NonZeroU32;

const DEFAULT_MIN_TIMER_PERIOD_MS: NonZeroU32 =
    NonZeroU32::new(1_000).expect("BUG: 1000 is non-zero");

/// Caps for background resources owned by a single [`crate::WasmWidgetRuntime`].
///
/// These defaults are intentionally conservative because widgets run in an
/// embedded environment. Hosts may override them through [`crate::RuntimeConfig`]
/// for trusted workloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeResourceLimits {
    /// Maximum total fetch slots (`host_fetch` and `host_file_open` in flight + delayed fetch queue).
    pub max_fetches: usize,
    /// Maximum active WebSocket connections.
    pub max_websockets: usize,
    /// Maximum active TCP/TLS sockets combined.
    pub max_sockets: usize,
    /// Maximum active mDNS browse sessions.
    pub max_mdns_browses: usize,
    /// Maximum active mDNS registrations.
    pub max_mdns_registrations: usize,
    /// Maximum active SSDP searches.
    pub max_ssdp_searches: usize,
    /// Maximum active UDP broadcast sessions.
    pub max_udp_broadcasts: usize,
    /// Maximum active HTTP listeners.
    pub max_http_listeners: usize,
    /// Maximum image-decode jobs in flight (background decode threads).
    pub max_image_decodes: usize,
    /// Largest message or frame a WebSocket accepts.
    ///
    /// A larger one closes the socket with 1009 instead of being buffered whole,
    /// as the reader would otherwise hold up to tungstenite's 64 MiB default.
    pub max_websocket_message_bytes: usize,
    /// Maximum active periodic timers.
    pub max_timers: usize,
    /// Shortest period a timer may run at.
    ///
    /// Timers exist for background work such as sampling;
    /// animation runs on frame requests instead.
    pub min_timer_period_ms: NonZeroU32,
}

impl Default for RuntimeResourceLimits {
    fn default() -> Self {
        Self {
            max_fetches: 16,
            max_websockets: 4,
            max_sockets: 8,
            max_mdns_browses: 4,
            max_mdns_registrations: 4,
            max_ssdp_searches: 4,
            max_udp_broadcasts: 4,
            max_http_listeners: 2,
            max_image_decodes: 1,
            max_websocket_message_bytes: 4 * 1024 * 1024,
            max_timers: 4,
            min_timer_period_ms: DEFAULT_MIN_TIMER_PERIOD_MS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RuntimeResourceLimits;

    #[test]
    fn defaults_are_non_zero() {
        let limits = RuntimeResourceLimits::default();

        assert!(limits.max_fetches > 0);
        assert!(limits.max_websockets > 0);
        assert!(limits.max_sockets > 0);
        assert!(limits.max_mdns_browses > 0);
        assert!(limits.max_mdns_registrations > 0);
        assert!(limits.max_ssdp_searches > 0);
        assert!(limits.max_udp_broadcasts > 0);
        assert!(limits.max_http_listeners > 0);
        assert!(limits.max_image_decodes > 0);
        assert!(limits.max_websocket_message_bytes > 0);
        assert!(limits.max_timers > 0);
    }
}
