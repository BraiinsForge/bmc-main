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

//! Valves, such as a water main's or a gas line's, which open, close and stop as a cover does,
//! and some of which move to a position.

pub use super::cover::{Features, Position, State, can_close, can_stop, features, position, state};
use super::{DEVICE_CLASS, cover};
use crate::{Entity, ServiceCall};

pub(super) const DOMAIN: &str = "valve";
pub const ATTRIBUTES: &[&str] = cover::ATTRIBUTES;

/// What a valve lets through, as its device class names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClass {
    Gas,
    Water,
}

/// None for a valve without a device class, or with one this crate does not know.
#[must_use]
pub fn device_class(valve: &Entity) -> Option<DeviceClass> {
    match valve.text(DEVICE_CLASS)? {
        "gas" => Some(DeviceClass::Gas),
        "water" => Some(DeviceClass::Water),
        _ => None,
    }
}

/// The frontend's `canOpen` for a valve: without a position, the state `open` reads as fully open, unlike a cover's.
#[must_use]
pub fn can_open(valve: &Entity) -> bool {
    cover::can_head(
        valve,
        cover::at_end(valve, Position::FULLY_OPEN, State::Open),
        State::Opening,
    )
}

#[must_use]
pub fn open_valve() -> ServiceCall {
    ServiceCall::new(DOMAIN, "open_valve")
}

#[must_use]
pub fn close_valve() -> ServiceCall {
    ServiceCall::new(DOMAIN, "close_valve")
}

#[must_use]
pub fn stop_valve() -> ServiceCall {
    ServiceCall::new(DOMAIN, "stop_valve")
}

/// Stops a moving valve that supports stopping; else opens a closed one,
/// and moves any other opposite to its last move.
#[must_use]
pub fn toggle() -> ServiceCall {
    ServiceCall::new(DOMAIN, "toggle")
}

#[must_use]
pub fn set_valve_position(position: Position) -> ServiceCall {
    ServiceCall {
        data: cover::position_data(position),
        ..ServiceCall::new(DOMAIN, "set_valve_position")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AttributeValue, ServiceData};
    use bmc_wasm_sdk::wasm_test;

    fn valve(state: &str, attributes: Vec<(&str, AttributeValue)>) -> Entity {
        Entity::tracked(state, attributes, ATTRIBUTES)
    }

    #[wasm_test]
    fn the_device_class_is_read_from_a_tracked_attribute() {
        let class = |name: &str| {
            device_class(&valve(
                "open",
                vec![(DEVICE_CLASS, AttributeValue::Text(name.to_owned()))],
            ))
        };
        assert_eq!(class("gas"), Some(DeviceClass::Gas));
        assert_eq!(class("water"), Some(DeviceClass::Water));
        assert_eq!(class("garage"), None, "a cover's");
    }

    #[wasm_test]
    fn a_valve_without_a_position_is_fully_open_while_it_says_open() {
        assert!(!can_open(&valve("open", vec![])));
        assert!(
            cover::can_open(&valve("open", vec![])),
            "a cover would still open"
        );
        assert!(can_open(&valve("closed", vec![])));
        assert!(!can_open(&valve("opening", vec![])));
    }

    #[wasm_test]
    fn a_valve_with_a_position_opens_until_it_reads_100() {
        let at = |position| {
            valve(
                "open",
                vec![("current_position", AttributeValue::Number(position))],
            )
        };
        assert!(can_open(&at(42.0)));
        assert!(!can_open(&at(100.0)));
    }

    #[wasm_test]
    fn each_command_calls_its_valve_service() {
        let services = [
            (open_valve(), "open_valve"),
            (close_valve(), "close_valve"),
            (stop_valve(), "stop_valve"),
            (toggle(), "toggle"),
        ];
        for (call, service) in services {
            assert_eq!(call, ServiceCall::new("valve", service));
        }
        let position = set_valve_position(Position::from_percent(25));
        assert_eq!(
            (position.domain, position.service),
            ("valve", "set_valve_position")
        );
        assert_eq!(position.data, ServiceData::new().integer("position", 25));
    }
}
