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
fn a_client_too_old_to_ask_for_alarms_is_not_told_of_them() {
    let caps = Capability::Brightness | Capability::Alarms;
    assert_eq!(
        (caps_known_at(caps, 4), caps_known_at(caps, 5)),
        (Capability::Brightness, caps)
    );
}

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
    assert!(all.contains(Capability::Alarms));

    let bfm = caps_for_product(Product::Bfm100);
    assert!(bfm.contains(Capability::Brightness));
    assert!(!bfm.contains(Capability::Sound));
    assert!(bfm.contains(Capability::WifiSetup));
    assert!(!bfm.contains(Capability::Alarms));

    for p in [Product::Bmm100, Product::Bmm101] {
        let bmm = caps_for_product(p);
        assert!(bmm.contains(Capability::Brightness));
        assert!(!bmm.contains(Capability::Sound));
        assert!(!bmm.contains(Capability::WifiSetup));
        assert!(!bmm.contains(Capability::Alarms));
    }
}

mod bind_wire;
