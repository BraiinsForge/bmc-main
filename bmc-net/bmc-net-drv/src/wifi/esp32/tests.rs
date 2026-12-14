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

use strum::IntoEnumIterator;

use super::*;

#[test]
fn a_wpa2_wpa3_network_is_joined_as_wpa2() {
    assert_eq!(
        station_encryption(EncryptionType::Wpa2_3),
        EncryptionType::Wpa2
    );
}

#[test]
fn every_other_encryption_is_joined_as_requested() {
    for requested in EncryptionType::iter().filter(|e| *e != EncryptionType::Wpa2_3) {
        assert_eq!(station_encryption(requested), requested);
    }
}
