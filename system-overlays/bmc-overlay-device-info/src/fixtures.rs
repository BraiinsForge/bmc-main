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

//! Data the screens are staged and tested with, shared by the gallery and the tests.

use bmc_system_overlay::{WifiNetworkId, WifiScanEntry};

/// A scan as bmc would report it: the setup AP itself,
/// a name seen from two access points, open and secured
/// networks across the signal bands, and a name too long for its row.
///
/// Eleven sightings, nine of them listed: three pages on the Deck.
#[must_use]
pub fn scan(setup_ssid: &str) -> Vec<WifiScanEntry> {
    [
        ("HomeNet", -48, true),
        (setup_ssid, -30, false),
        ("Cafe Guest", -58, false),
        ("HomeNet", -71, true),
        ("Neighbour-5G", -66, true),
        ("TP-Link_4F2A", -73, true),
        (
            "Apartment 4B Fritz!Box 7590 Mesh Repeater Upstairs",
            -77,
            true,
        ),
        ("Library Free Wi-Fi", -79, false),
        ("DIRECT-7Q-HP LaserJet", -82, true),
        ("Vodafone-Home", -85, true),
        ("eduroam", -88, true),
    ]
    .into_iter()
    .zip(0..)
    .map(|((ssid, signal_dbm, secured), id)| WifiScanEntry {
        id: WifiNetworkId::new(id),
        ssid: ssid.to_owned(),
        signal_dbm,
        secured,
    })
    .collect()
}
