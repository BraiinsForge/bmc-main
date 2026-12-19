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

//! Server state and dispatch for the `deck_platform_v1` protocol.
//!
//! The capability set, the product name, the display and the system version are fixed at compositor start
//! and sent once per bind. The packages version can change as the compositor runs,
//! so the bound resources are kept to tell them.

use ::deck_platform_v1::server::deck_platform_v1::{
    self, Capability, DeckPlatformV1, DisplayShape as WireDisplayShape,
};
use bmc_platform::{DisplayShape, HardwareCapabilities, HardwareProfile};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::state::CompositorState;
use super::wire_text::wire_text;

const PRODUCT_NAME_SINCE: u32 = 2;
const DISPLAY_INFO_SINCE: u32 = 3;
/// Mirrors `since="4"` on the `cable_parks_setup_ap` capability.
const CABLE_PARKS_SETUP_AP_SINCE: u32 = 4;

/// The wire bitfield for a hardware profile's capability set.
#[must_use]
pub fn caps_wire(caps: HardwareCapabilities) -> Capability {
    let mut wire = Capability::empty();
    wire.set(Capability::Wifi, caps.wifi_supported);
    wire.set(Capability::Ethernet, caps.ethernet_supported);
    wire.set(Capability::Mining, caps.mining_supported);
    wire.set(Capability::BoserManaged, caps.boser_managed);
    wire.set(Capability::CableParksSetupAp, caps.cable_parks_setup_ap());
    wire
}

/// `caps` as a resource bound at `version` may see them.
fn caps_for_version(caps: Capability, version: u32) -> Capability {
    if version >= CABLE_PARKS_SETUP_AP_SINCE {
        caps
    } else {
        caps - Capability::CableParksSetupAp
    }
}

/// The display's logical size and shape as `display_info` carries them.
#[derive(Debug, Clone, Copy)]
pub struct WireDisplay {
    pub width: u32,
    pub height: u32,
    pub shape: WireDisplayShape,
}

/// What every `deck_platform_v1` bind is told.
#[derive(Debug, Clone)]
pub struct PlatformState {
    pub caps: Capability,
    pub product_name: &'static str,
    pub display: WireDisplay,
    /// `None` on a device that cannot tell its version.
    pub system_version: Option<String>,
    /// `None` until bmc tells it, and on a device that cannot.
    packages_version: Option<String>,
    resources: Vec<DeckPlatformV1>,
}

impl PlatformState {
    #[must_use]
    pub fn new(profile: &HardwareProfile) -> Self {
        Self {
            caps: caps_wire(profile.capabilities()),
            product_name: profile.product.display_name(),
            display: WireDisplay {
                width: profile.display.logical_width,
                height: profile.display.logical_height,
                shape: match profile.display.shape {
                    DisplayShape::Rectangular => WireDisplayShape::Rectangular,
                    DisplayShape::Round => WireDisplayShape::Round,
                },
            },
            system_version: None,
            packages_version: None,
            resources: Vec::new(),
        }
    }

    /// Keep `version` for later binds, and tell the bound resources when it changed.
    pub fn set_packages_version(&mut self, version: Option<String>) {
        if self.packages_version == version {
            return;
        }
        self.packages_version = version;
        self.resources.retain(Resource::is_alive);
        if let Some(version) = &self.packages_version {
            for resource in &self.resources {
                send_packages_version(resource, version);
            }
        }
    }
}

fn send_packages_version(resource: &DeckPlatformV1, version: &str) {
    if resource.version() >= deck_platform_v1::EVT_PACKAGES_VERSION_SINCE {
        resource.packages_version(wire_text(version));
    }
}

impl GlobalDispatch<DeckPlatformV1, ()> for CompositorState {
    fn bind(
        state: &mut Self,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckPlatformV1>,
        (): &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(resource, ());
        resource.capabilities(caps_for_version(state.platform.caps, resource.version()));
        if resource.version() >= PRODUCT_NAME_SINCE {
            resource.product_name(wire_text(state.platform.product_name));
        }
        if resource.version() >= DISPLAY_INFO_SINCE {
            let display = state.platform.display;
            resource.display_info(display.width, display.height, display.shape);
        }
        if let Some(version) = &state.platform.system_version
            && resource.version() >= deck_platform_v1::EVT_SYSTEM_VERSION_SINCE
        {
            resource.system_version(wire_text(version.as_str()));
        }
        if let Some(version) = &state.platform.packages_version {
            send_packages_version(&resource, version);
        }
        state.platform.resources.retain(Resource::is_alive);
        state.platform.resources.push(resource);
    }
}

impl Dispatch<DeckPlatformV1, ()> for CompositorState {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &DeckPlatformV1,
        request: deck_platform_v1::Request,
        (): &(),
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            deck_platform_v1::Request::Destroy => {
                state.platform.resources.retain(|bound| bound != resource);
            }
            other => tracing::warn!("Unknown deck_platform_v1 request: {other:?}"),
        }
    }
}

/// Advertise the `deck_platform_v1` global.
pub fn create_global(display: &DisplayHandle) {
    display.create_global::<CompositorState, DeckPlatformV1, ()>(
        DeckPlatformV1::interface().version,
        (),
    );
}

#[cfg(test)]
mod tests {
    use bmc_platform::{HardwareProfile, Product};

    use super::*;

    fn wire_for(product: Product) -> Capability {
        caps_wire(HardwareProfile::for_product(product).capabilities())
    }

    #[test]
    fn deck_has_wifi_and_nothing_mining_related() {
        let deck = wire_for(Product::Bmc100);
        assert_eq!(deck, Capability::Wifi);
    }

    #[test]
    fn miner_boards_advertise_mining_and_boser() {
        for product in [Product::Bmm100, Product::Bmm101, Product::Bfm100] {
            let caps = wire_for(product);
            assert!(caps.contains(Capability::Mining), "{product:?}");
            assert!(caps.contains(Capability::BoserManaged), "{product:?}");
            assert!(caps.contains(Capability::Ethernet), "{product:?}");
        }
        assert!(!wire_for(Product::Bmm100).contains(Capability::Wifi));
        assert!(wire_for(Product::Bmm101).contains(Capability::Wifi));
    }
}

/// Drives a real in-process Wayland client/server handshake
/// so the bind is checked as a client sees it:
/// the capability event arrives and carries the profile's bits,
/// a v2 bind is told the product name after it,
/// a v3 bind the display after that,
/// and only a v4 bind sees the cable-parking bit.
#[cfg(test)]
mod bind_wire_test {
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    use ::deck_platform_v1::client::deck_platform_v1::{self as client_api, Capability};
    use bmc_platform::{HardwareProfile, Product};
    use smithay::reexports::wayland_server::Display;
    use wayland_client::protocol::wl_registry;
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};

    use crate::compositor::state::{ClientState, CompositorState};

    #[derive(Default)]
    struct TestClient {
        /// Interface version to bind; 1 plays an older client.
        bind_version: u32,
        platform: Option<client_api::DeckPlatformV1>,
        seen: Vec<u32>,
        product_name: Option<String>,
        display: Option<SeenDisplay>,
        system_version: Option<String>,
        packages_versions: Vec<String>,
    }

    /// `display_info` as the client receives it: `shape` is the raw wire value.
    #[derive(Debug, PartialEq, Eq)]
    struct SeenDisplay {
        width: u32,
        height: u32,
        shape: u32,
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
                && interface == "deck_platform_v1"
            {
                state.platform = Some(registry.bind::<client_api::DeckPlatformV1, _, _>(
                    name,
                    version.min(state.bind_version),
                    qh,
                    (),
                ));
            }
        }
    }

    impl Dispatch<client_api::DeckPlatformV1, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &client_api::DeckPlatformV1,
            event: client_api::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                client_api::Event::Capabilities { capabilities } => {
                    state.seen.push(match capabilities {
                        WEnum::Value(caps) => caps.bits(),
                        WEnum::Unknown(raw) => raw,
                    });
                }
                client_api::Event::ProductName { name } => {
                    assert!(
                        state.product_name.replace(name).is_none(),
                        "BUG: product_name must arrive once per bind"
                    );
                }
                client_api::Event::DisplayInfo {
                    width,
                    height,
                    shape,
                } => {
                    assert!(
                        state.product_name.is_some(),
                        "BUG: display_info must follow product_name"
                    );
                    let shape = match shape {
                        WEnum::Value(shape) => shape.into(),
                        WEnum::Unknown(raw) => raw,
                    };
                    assert!(
                        state
                            .display
                            .replace(SeenDisplay {
                                width,
                                height,
                                shape
                            })
                            .is_none(),
                        "BUG: display_info must arrive once per bind"
                    );
                }
                client_api::Event::SystemVersion { version } => {
                    assert!(
                        state.system_version.replace(version).is_none(),
                        "BUG: system_version must arrive once per bind"
                    );
                }
                client_api::Event::PackagesVersion { version } => {
                    state.packages_versions.push(version);
                }
                other => panic!("BUG: unexpected deck_platform_v1 event {other:?}"),
            }
        }
    }

    fn compositor(product: Product) -> (Display<CompositorState>, CompositorState) {
        let display: Display<CompositorState> =
            Display::new().expect("BUG: test Wayland display should initialize");
        let compositor = CompositorState::new(
            &display,
            480,
            1280,
            480,
            1280,
            60_000,
            "test-seat",
            &HardwareProfile::for_product(product),
        );
        (display, compositor)
    }

    /// A client bound to a compositor that knows both versions, and all it was told.
    struct Bound {
        display: Display<CompositorState>,
        compositor: CompositorState,
        conn: Connection,
        queue: EventQueue<TestClient>,
        client: TestClient,
    }

    impl Bound {
        fn pump(&mut self) {
            pump(
                &mut self.display,
                &mut self.compositor,
                &self.conn,
                &mut self.queue,
                &mut self.client,
            );
        }
    }

    fn bind_and_collect(product: Product, bind_version: u32) -> TestClient {
        bind(product, bind_version).client
    }

    fn bind(product: Product, bind_version: u32) -> Bound {
        let (mut display, mut compositor) = compositor(product);
        compositor.platform.system_version = Some("26.12.0".to_owned());
        compositor
            .platform
            .set_packages_version(Some("2026.09.18-39e9db98-26.10".to_owned()));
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
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );
        assert!(
            client.platform.is_some(),
            "BUG: deck_platform_v1 global should have been advertised"
        );
        // The bind itself, then the events the server answers it with.
        pump(
            &mut display,
            &mut compositor,
            &conn,
            &mut queue,
            &mut client,
        );

        Bound {
            display,
            compositor,
            conn,
            queue,
            client,
        }
    }

    fn pump(
        display: &mut Display<CompositorState>,
        compositor: &mut CompositorState,
        conn: &Connection,
        queue: &mut EventQueue<TestClient>,
        client: &mut TestClient,
    ) {
        conn.flush()
            .expect("BUG: test client flush should succeed on a live socket pair");
        display
            .dispatch_clients(compositor)
            .expect("BUG: test server dispatch should succeed on a live socket pair");
        display
            .flush_clients()
            .expect("BUG: test server flush should succeed on a live socket pair");
        queue
            .blocking_dispatch(client)
            .expect("BUG: test client dispatch should succeed once the server has replied");
    }

    #[test]
    fn a_bind_on_a_miner_is_told_it_mines() {
        let seen = bind_and_collect(Product::Bmm101, 2).seen;
        assert_eq!(seen.len(), 1, "exactly one capabilities event: {seen:?}");
        let caps = Capability::from_bits_truncate(seen[0]);
        assert!(caps.contains(Capability::Mining));
        assert!(caps.contains(Capability::Wifi));
    }

    #[test]
    fn a_bind_on_a_deck_is_not_told_it_mines() {
        let seen = bind_and_collect(Product::Bmc100, 2).seen;
        assert_eq!(seen.len(), 1, "exactly one capabilities event: {seen:?}");
        let caps = Capability::from_bits_truncate(seen[0]);
        assert!(!caps.contains(Capability::Mining));
        assert!(caps.contains(Capability::Wifi));
    }

    #[test]
    fn a_v4_bind_learns_whether_a_cable_parks_the_setup_ap() {
        let parks = |product| {
            let seen = bind_and_collect(product, 4).seen;
            Capability::from_bits_truncate(seen[0]).contains(Capability::CableParksSetupAp)
        };
        assert_eq!(
            (parks(Product::Bmm101), parks(Product::Bmc100)),
            (true, false),
            "a Mini Miner's cable parks the setup AP, bmc keeps a Deck's up"
        );
    }

    #[test]
    fn a_v3_bind_is_never_told_of_cable_parking() {
        let seen = bind_and_collect(Product::Bmm101, 3).seen;
        assert!(
            !Capability::from_bits_truncate(seen[0]).contains(Capability::CableParksSetupAp),
            "a client bound before version 4 does not know the bit"
        );
    }

    #[test]
    fn a_v2_bind_is_told_the_product_name() {
        assert_eq!(
            bind_and_collect(Product::Bmm101, 2).product_name.as_deref(),
            Some("Braiins Mini Miner")
        );
        assert_eq!(
            bind_and_collect(Product::Bmc100, 2).product_name.as_deref(),
            Some("Braiins Deck")
        );
    }

    #[test]
    fn a_v3_bind_is_told_the_display() {
        let round = client_api::DisplayShape::Round.into();
        let rectangular = client_api::DisplayShape::Rectangular.into();
        assert_eq!(
            bind_and_collect(Product::Bfm100, 3).display,
            Some(SeenDisplay {
                width: 480,
                height: 480,
                shape: round
            })
        );
        assert_eq!(
            bind_and_collect(Product::Bmm101, 3).display,
            Some(SeenDisplay {
                width: 480,
                height: 320,
                shape: rectangular
            })
        );
    }

    #[test]
    fn a_v2_bind_is_not_sent_the_display() {
        let client = bind_and_collect(Product::Bmm101, 2);
        assert!(client.product_name.is_some());
        assert_eq!(client.display, None);
    }

    #[test]
    fn a_v1_bind_is_not_sent_the_product_name() {
        let client = bind_and_collect(Product::Bmm101, 1);
        assert_eq!(client.seen.len(), 1);
        assert_eq!(client.product_name, None);
    }

    #[test]
    fn a_v5_bind_is_told_the_system_version_and_a_v4_bind_is_not() {
        let version_at = |bind_version| {
            let client = bind_and_collect(Product::Bmc100, bind_version);
            client.system_version
        };
        assert_eq!(
            (version_at(5).as_deref(), version_at(4)),
            (Some("26.12.0"), None)
        );
    }

    #[test]
    fn a_v5_bind_is_told_the_packages_version_and_a_v4_bind_is_not() {
        let versions_at =
            |bind_version| bind_and_collect(Product::Bmc100, bind_version).packages_versions;
        assert_eq!(
            (versions_at(5), versions_at(4)),
            (vec!["2026.09.18-39e9db98-26.10".to_owned()], Vec::new())
        );
    }

    #[test]
    fn a_package_upgrade_reaches_a_client_already_bound() {
        let mut bound = bind(Product::Bmc100, 5);

        bound
            .compositor
            .platform
            .set_packages_version(Some("2026.10.19-5a1c0e2d-26.10".to_owned()));
        bound.pump();

        assert_eq!(
            bound.client.packages_versions,
            ["2026.09.18-39e9db98-26.10", "2026.10.19-5a1c0e2d-26.10"]
        );
    }
}
