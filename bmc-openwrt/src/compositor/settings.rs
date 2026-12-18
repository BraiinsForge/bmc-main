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

//! Server state and dispatch for the vendored `deck_settings_v1` protocol.
//!
//! Tracks the bound `deck_settings_v1` resources (one per overlay client), the
//! last effective brightness, volume, night-mode state, and setup-AP SSID
//! (replayed on bind), and buffers incoming requests as [`SettingsAction`]s the
//! compositor loop drains and forwards to bmc. The cached state and request
//! buffer are testable without live Wayland resources.

use ::deck_settings_v1::server::deck_settings_v1::{self, Capability, DeckSettingsV1};
use bmc::compositor::DeclineReason;
use bmc_platform::{HardwareCapabilities, HardwareProfile, Product};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::layer_surface::Preemption;
use super::state::CompositorState;
use super::wire_text::wire_text;

/// A control request from the overlay, drained by the compositor loop and
/// forwarded to bmc through the widget action channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    SetBrightness(u8),
    SetVolume(u8),
    ToggleNightMode,
    Restart,
    ReconfigureWifi,
}

/// Tracks bound settings resources and the values replayed to late binders.
#[derive(Debug)]
pub struct SettingsState {
    pub resources: Vec<DeckSettingsV1>,
    /// Static per-product capability set, emitted first on every bind.
    pub caps: Capability,
    pub last_brightness: Option<u8>,
    pub last_volume: Option<u8>,
    pub last_wifi_ap: Option<String>,
    pub last_night_mode: Option<(bool, Option<String>)>,
    pub pending_actions: Vec<SettingsAction>,
}

/// The wl_seat-style capability set for a hardware product.
/// Sound comes from the hardware profile; WiFi setup matches the tray's mac80211-only gate
/// (the BMM boards drive their ESP32 AP through a separate firmware path).
pub fn caps_for_profile(
    profile: &HardwareProfile,
    hardware_capabilities: &HardwareCapabilities,
) -> Capability {
    let mut caps = match profile.product {
        Product::Bmc100 | Product::Bfm100 => Capability::Brightness | Capability::WifiSetup,
        Product::Bmm100 | Product::Bmm101 => Capability::Brightness,
    };
    caps.set(Capability::Sound, hardware_capabilities.sound_supported);
    caps
}

impl SettingsState {
    pub fn new(caps: Capability) -> Self {
        Self {
            resources: Vec::new(),
            caps,
            last_brightness: None,
            last_volume: None,
            last_wifi_ap: None,
            last_night_mode: None,
            pending_actions: Vec::new(),
        }
    }

    /// Drop dead resources. Pure over the resource list. The disconnect
    /// backstop: a client that vanishes without a `destroy` is reaped here on
    /// the next emit.
    pub fn prune(&mut self) {
        self.resources.retain(Resource::is_alive);
    }

    /// Remove a session by resource identity, on its `destroy` request. Mirrors
    /// `screen_edge.rs` rather than depending on `is_alive` during the
    /// destructor.
    pub fn remove(&mut self, resource: &DeckSettingsV1) {
        self.resources.retain(|r| r != resource);
    }

    pub fn drain_actions(&mut self) -> Vec<SettingsAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Record the effective brightness and emit it to every live resource.
    pub fn set_brightness(&mut self, value: u8) {
        self.last_brightness = Some(value);
        self.prune();
        for r in &self.resources {
            r.brightness(u32::from(value));
        }
    }

    /// Record the setup-AP SSID (`None` = inactive) and emit it; an inactive
    /// state is sent as the empty string.
    pub fn set_wifi_ap(&mut self, ssid: Option<String>) {
        self.last_wifi_ap.clone_from(&ssid);
        self.prune();
        let s = wire_text(ssid.unwrap_or_default());
        for r in &self.resources {
            r.wifi_ap(s.clone());
        }
    }

    /// Record the effective volume and emit it to every live v2 resource with
    /// the sound capability; on non-sound platforms the emit dies here so bmc
    /// stays platform-agnostic.
    pub fn set_volume(&mut self, value: u8) {
        if !self.caps.contains(Capability::Sound) {
            return;
        }
        self.last_volume = Some(value);
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            r.volume(u32::from(value));
        }
    }

    /// Record the night-mode state and emit it to every live v2 resource.
    pub fn set_night_mode(&mut self, active: bool, until: Option<String>) {
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            r.night_mode(u32::from(active), until.clone().map(wire_text));
        }
        self.last_night_mode = Some((active, until));
    }

    /// One-shot decline notification: no cache, no bind replay.
    pub fn restart_declined(&mut self, reason: DeclineReason) {
        let reason = match reason {
            DeclineReason::UpgradeInProgress => deck_settings_v1::DeclineReason::UpgradeInProgress,
            DeclineReason::RestartFailed => deck_settings_v1::DeclineReason::RestartFailed,
        };
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 2) {
            if r.version() >= deck_settings_v1::EVT_RESTART_DECLINED_REASON_SINCE {
                r.restart_declined_reason(reason);
            } else {
                r.restart_declined(wire_text(reason.english()));
            }
        }
    }

    /// Tell every live v3 resource how the modal overlays changed, as the wire's flag:
    /// 1 when one maps over the scene, also over another, 0 once none is left.
    /// The tray retracts on 1. No cache, no bind replay.
    pub fn set_preempted(&mut self, preemption: Preemption) {
        let active = u32::from(preemption == Preemption::Begins);
        self.prune();
        for r in self.resources.iter().filter(|r| r.version() >= 3) {
            r.preempted(active);
        }
    }
}

impl GlobalDispatch<DeckSettingsV1, ()> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckSettingsV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        // Capabilities go out first, before any value replay, so the overlay
        // can gate its controls before rendering. Replay current values so a
        // late binder learns the state immediately. Only emit brightness and
        // volume once bmc has reported a real value — emitting 0 on a cold
        // cache would snap the slider to minimum until the first broadcast.
        // wifi_ap empty-on-unknown is fine: empty legitimately means "setup
        // inactive".
        if resource.version() >= 2 {
            resource.capabilities(state.settings.caps);
        }
        if let Some(b) = state.settings.last_brightness {
            resource.brightness(u32::from(b));
        }
        if resource.version() >= 2 {
            if state.settings.caps.contains(Capability::Sound)
                && let Some(v) = state.settings.last_volume
            {
                resource.volume(u32::from(v));
            }
            if let Some((active, until)) = state.settings.last_night_mode.clone() {
                resource.night_mode(u32::from(active), until.map(wire_text));
            }
        }
        resource.wifi_ap(wire_text(
            state.settings.last_wifi_ap.clone().unwrap_or_default(),
        ));
        state.settings.resources.push(resource);
    }
}

impl Dispatch<DeckSettingsV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckSettingsV1,
        request: deck_settings_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            deck_settings_v1::Request::SetBrightness { value } => {
                if !state.settings.caps.contains(Capability::Brightness) {
                    tracing::warn!("ignoring set_brightness: no brightness capability");
                    return;
                }
                let clamped = u8::try_from(value.min(100))
                    .expect("BUG: value.min(100) is in 0..=100, which fits u8");
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::SetBrightness(clamped));
            }
            deck_settings_v1::Request::SetVolume { value } => {
                if !state.settings.caps.contains(Capability::Sound) {
                    tracing::warn!("ignoring set_volume: no sound capability");
                    return;
                }
                let clamped = u8::try_from(value.min(100))
                    .expect("BUG: value.min(100) is in 0..=100, which fits u8");
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::SetVolume(clamped));
            }
            deck_settings_v1::Request::ToggleNightMode => {
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::ToggleNightMode);
            }
            deck_settings_v1::Request::Restart => {
                state.settings.pending_actions.push(SettingsAction::Restart);
            }
            deck_settings_v1::Request::ReconfigureWifi => {
                if !state.settings.caps.contains(Capability::WifiSetup) {
                    tracing::warn!("ignoring reconfigure_wifi: no wifi_setup capability");
                    return;
                }
                state
                    .settings
                    .pending_actions
                    .push(SettingsAction::ReconfigureWifi);
            }
            deck_settings_v1::Request::Destroy => {
                // Remove this session by resource identity, mirroring
                // screen_edge.rs — do not rely on `is_alive` timing during the
                // destructor (the spec requires the session drop on destroy).
                state.settings.remove(resource);
            }
            other => tracing::warn!("Unknown deck_settings_v1 request: {other:?}"),
        }
    }
}

/// Advertise the `deck_settings_v1` global.
pub fn create_global(display: &DisplayHandle) {
    display.create_global::<CompositorState, DeckSettingsV1, ()>(
        DeckSettingsV1::interface().version,
        (),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps_for_product(product: Product) -> Capability {
        let profile = HardwareProfile::for_product(product);
        caps_for_profile(&profile, &profile.capabilities())
    }

    // Note: the request clamp, `remove`-by-identity, and event fan-out all need
    // live Wayland resources, so they are exercised by the on-device path, not
    // faked here (a unit test that re-implements the clamp can never fail). The
    // two tests below cover the genuinely pure surface.

    #[test]
    fn caches_last_values_for_late_bind() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        // set_* without resources just records (fan-out is a no-op).
        s.set_brightness(42);
        s.set_wifi_ap(Some("Deck setup".to_owned()));
        assert_eq!(s.last_brightness, Some(42));
        assert_eq!(s.last_wifi_ap.as_deref(), Some("Deck setup"));
        s.set_wifi_ap(None);
        assert_eq!(s.last_wifi_ap, None);
    }

    #[test]
    fn drain_actions_empties_the_buffer() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        s.pending_actions.push(SettingsAction::ReconfigureWifi);
        assert_eq!(s.drain_actions(), vec![SettingsAction::ReconfigureWifi]);
        assert!(s.drain_actions().is_empty());
    }

    #[test]
    fn caches_volume_and_night_mode_for_late_bind() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        s.set_volume(35);
        s.set_night_mode(true, Some("06:30".to_owned()));
        assert_eq!(s.last_volume, Some(35));
        assert_eq!(s.last_night_mode, Some((true, Some("06:30".to_owned()))));
    }

    #[test]
    fn does_not_cache_volume_without_sound_capability() {
        let mut s = SettingsState::new(caps_for_product(Product::Bfm100));
        s.set_volume(35);
        assert_eq!(s.last_volume, None);
    }

    // restart_declined is one-shot: bind replays exactly the caches below, so
    // proving they all stay empty proves a late binder never sees a decline.
    #[test]
    fn restart_declined_populates_no_replay_cache() {
        let mut s = SettingsState::new(caps_for_product(Product::Bmc100));
        s.restart_declined(DeclineReason::UpgradeInProgress);
        assert_eq!(s.last_brightness, None);
        assert_eq!(s.last_volume, None);
        assert_eq!(s.last_wifi_ap, None);
        assert_eq!(s.last_night_mode, None);
    }

    #[test]
    fn caps_match_product_gates() {
        let all = caps_for_product(Product::Bmc100);
        assert!(all.contains(Capability::Brightness));
        assert!(all.contains(Capability::Sound));
        assert!(all.contains(Capability::WifiSetup));

        let bfm = caps_for_product(Product::Bfm100);
        assert!(bfm.contains(Capability::Brightness));
        assert!(!bfm.contains(Capability::Sound));
        assert!(bfm.contains(Capability::WifiSetup));

        for p in [Product::Bmm100, Product::Bmm101] {
            let bmm = caps_for_product(p);
            assert!(bmm.contains(Capability::Brightness));
            assert!(!bmm.contains(Capability::Sound));
            assert!(!bmm.contains(Capability::WifiSetup));
        }
    }
}

/// Drives a real in-process Wayland client/server pair
/// so a declined restart is checked as each tray sees it:
/// a v3 bind is sent the English sentence, a v4 bind the reason as a kind.
#[cfg(test)]
mod bind_wire_test {
    use std::io::ErrorKind;
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use ::deck_settings_v1::client::deck_settings_v1::{self as client_api, DeclineReason};
    use bmc::compositor::DeclineReason as BmcDeclineReason;
    use bmc_platform::{HardwareProfile, Product};
    use smithay::reexports::wayland_server::Display;
    use wayland_client::backend::WaylandError;
    use wayland_client::protocol::wl_registry;
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};

    use crate::compositor::state::{ClientState, CompositorState};

    #[derive(Default)]
    struct TestClient {
        bind_version: u32,
        settings: Option<client_api::DeckSettingsV1>,
        sentences: Vec<String>,
        reasons: Vec<WEnum<DeclineReason>>,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for TestClient {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            (): &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
                && interface == "deck_settings_v1"
            {
                state.settings = Some(registry.bind::<client_api::DeckSettingsV1, _, _>(
                    name,
                    version.min(state.bind_version),
                    qh,
                    (),
                ));
            }
        }
    }

    impl Dispatch<client_api::DeckSettingsV1, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &client_api::DeckSettingsV1,
            event: client_api::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let client_api::Event::RestartDeclined { reason } = event {
                state.sentences.push(reason);
            } else if let client_api::Event::RestartDeclinedReason { reason } = event {
                state.reasons.push(reason);
            }
        }
    }

    /// What a tray bound at `bind_version` hears of a restart declined for an upgrade in progress.
    fn decline_as_seen_at(bind_version: u32) -> TestClient {
        let mut display: Display<CompositorState> =
            Display::new().expect("BUG: test Wayland display should initialize");
        let mut compositor = CompositorState::new(
            &display,
            480,
            1280,
            480,
            1280,
            60_000,
            "test-seat",
            &HardwareProfile::for_product(Product::Bmc100),
        );
        let (server_stream, client_stream) =
            UnixStream::pair().expect("BUG: unix socket pair should be creatable");
        display
            .handle()
            .insert_client(server_stream, Arc::new(ClientState::default()))
            .expect("BUG: test client stream should be insertable into a fresh display");
        let conn = Connection::from_socket(client_stream)
            .expect("BUG: test client socket should form a valid connection");
        let mut queue: EventQueue<TestClient> = conn.new_event_queue();
        let qh = queue.handle();
        let mut client = TestClient {
            bind_version,
            ..TestClient::default()
        };

        conn.display().get_registry(&qh, ());
        // The registry's globals, then the bind and what it replays.
        for _ in 0..2 {
            conn.flush()
                .expect("BUG: test client flush should succeed on a live socket pair");
            display
                .dispatch_clients(&mut compositor)
                .expect("BUG: test server dispatch should succeed on a live socket pair");
            display
                .flush_clients()
                .expect("BUG: test server flush should succeed on a live socket pair");
            queue
                .blocking_dispatch(&mut client)
                .expect("BUG: test client dispatch should succeed once the server has replied");
        }
        assert!(
            client.settings.is_some(),
            "BUG: deck_settings_v1 global should have been advertised"
        );

        compositor
            .settings
            .restart_declined(BmcDeclineReason::UpgradeInProgress);
        display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
        // What the server sent is already in the socket. Read only that,
        // so a decline that sends nothing fails the test rather than hanging it.
        if let Some(guard) = queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => panic!("BUG: test client read failed: {error}"),
            }
        }
        queue
            .dispatch_pending(&mut client)
            .expect("BUG: test client dispatch should succeed on what it has read");
        client
    }

    #[test]
    fn a_v3_tray_is_sent_the_english_sentence() {
        let client = decline_as_seen_at(3);
        assert_eq!(client.sentences, ["An upgrade is in progress"]);
        assert!(client.reasons.is_empty(), "{:?}", client.reasons);
    }

    #[test]
    fn a_v4_tray_is_sent_the_reason() {
        let client = decline_as_seen_at(4);
        assert_eq!(
            client.reasons,
            [WEnum::Value(DeclineReason::UpgradeInProgress)]
        );
        assert!(client.sentences.is_empty(), "{:?}", client.sentences);
    }
}
