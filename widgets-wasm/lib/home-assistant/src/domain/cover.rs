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

//! Covers: blinds, curtains, garage doors, gates and the like, which open, close and stop,
//! and some of which move to a position.
//!
//! A valve reads as a cover does, so the readers here take either, and [`super::valve`] re-exports them;
//! it has its own services, device classes and [`super::valve::can_open`].

use super::{
    ASSUMED_STATE, DEVICE_CLASS, SUPPORTED_FEATURES, UNAVAILABLE, assumed_state, feature_bits,
};
use crate::{Entity, ServiceCall, ServiceData};

pub(super) const DOMAIN: &str = "cover";
const CURRENT_POSITION: &str = "current_position";
pub const ATTRIBUTES: &[&str] = &[
    CURRENT_POSITION,
    SUPPORTED_FEATURES,
    DEVICE_CLASS,
    ASSUMED_STATE,
];
const POSITION: &str = "position";

/// `CoverEntityFeature`'s bits, which `ValveEntityFeature`'s match; the tilt bits above them are not read.
const OPEN: u32 = 1;
const CLOSE: u32 = 2;
const SET_POSITION: u32 = 4;
const STOP: u32 = 8;

/// The services a cover or a valve supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one independent bit of Home Assistant's supported_features"
)]
pub struct Features {
    pub open: bool,
    pub close: bool,
    pub set_position: bool,
    pub stop: bool,
}

#[must_use]
pub fn features(entity: &Entity) -> Features {
    let bits = feature_bits(entity);
    Features {
        open: bits & OPEN != 0,
        close: bits & CLOSE != 0,
        set_position: bits & SET_POSITION != 0,
        stop: bits & STOP != 0,
    }
}

/// Where a cover or a valve is, or which way it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Closed,
    Opening,
    Closing,
}

/// None while Home Assistant knows no state for it, or cannot reach it.
#[must_use]
pub fn state(entity: &Entity) -> Option<State> {
    match entity.state.as_deref()? {
        "open" => Some(State::Open),
        "closed" => Some(State::Closed),
        "opening" => Some(State::Opening),
        "closing" => Some(State::Closing),
        _ => None,
    }
}

/// Where a cover or a valve stands, in whole percent from 0 for closed to 100 for fully open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position(u8);

impl Position {
    pub const CLOSED: Self = Self(0);
    pub const FULLY_OPEN: Self = Self(100);

    /// `percent` clamped to 0–100.
    #[must_use]
    pub const fn from_percent(percent: u8) -> Self {
        if percent > Self::FULLY_OPEN.0 {
            Self::FULLY_OPEN
        } else {
            Self(percent)
        }
    }

    /// Rounded first, so 99.6 is fully open, as it reads 100 %.
    fn reported(number: f64) -> Self {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 0..=100 first"
        )]
        let percent = number
            .round()
            .clamp(f64::from(Self::CLOSED.0), f64::from(Self::FULLY_OPEN.0))
            as u8;
        Self(percent)
    }

    #[must_use]
    pub const fn as_percent(self) -> u8 {
        self.0
    }

    #[must_use]
    pub const fn is_closed(self) -> bool {
        self.0 == Self::CLOSED.0
    }

    #[must_use]
    pub const fn is_fully_open(self) -> bool {
        self.0 == Self::FULLY_OPEN.0
    }
}

/// None for one that reports no position.
#[must_use]
pub fn position(entity: &Entity) -> Option<Position> {
    entity.number(CURRENT_POSITION).map(Position::reported)
}

/// What a cover covers, as its device class names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClass {
    Awning,
    Blind,
    Curtain,
    Damper,
    Door,
    Garage,
    Gate,
    Shade,
    Shutter,
    Window,
}

/// None for a cover without a device class, or with one this crate does not know.
#[must_use]
pub fn device_class(cover: &Entity) -> Option<DeviceClass> {
    match cover.text(DEVICE_CLASS)? {
        "awning" => Some(DeviceClass::Awning),
        "blind" => Some(DeviceClass::Blind),
        "curtain" => Some(DeviceClass::Curtain),
        "damper" => Some(DeviceClass::Damper),
        "door" => Some(DeviceClass::Door),
        "garage" => Some(DeviceClass::Garage),
        "gate" => Some(DeviceClass::Gate),
        "shade" => Some(DeviceClass::Shade),
        "shutter" => Some(DeviceClass::Shutter),
        "window" => Some(DeviceClass::Window),
        _ => None,
    }
}

/// The frontend's `canOpen`: only its position tells a cover fully open, unlike a valve.
#[must_use]
pub fn can_open(cover: &Entity) -> bool {
    can_head(
        cover,
        position(cover).is_some_and(Position::is_fully_open),
        State::Opening,
    )
}

/// The frontend's `canClose`, for a valve too.
#[must_use]
pub fn can_close(entity: &Entity) -> bool {
    can_head(
        entity,
        at_end(entity, Position::CLOSED, State::Closed),
        State::Closing,
    )
}

/// The frontend's `canStop`, for a valve too: a stop always goes, even to one that seems to stand still.
#[must_use]
pub fn can_stop(entity: &Entity) -> bool {
    reachable(entity)
}

fn reachable(entity: &Entity) -> bool {
    entity.state.as_deref() != Some(UNAVAILABLE)
}

/// At the `end` position where it reports one, else in `state`.
pub(super) fn at_end(entity: &Entity, end: Position, state: State) -> bool {
    match position(entity) {
        Some(position) => position == end,
        None => self::state(entity) == Some(state),
    }
}

/// Whether a command toward an end can go: not while it is `at` that end or already `heading` there,
/// unless its state is only assumed.
pub(super) fn can_head(entity: &Entity, at: bool, heading: State) -> bool {
    reachable(entity) && (assumed_state(entity) || (!at && state(entity) != Some(heading)))
}

#[must_use]
pub fn open_cover() -> ServiceCall {
    ServiceCall::new(DOMAIN, "open_cover")
}

#[must_use]
pub fn close_cover() -> ServiceCall {
    ServiceCall::new(DOMAIN, "close_cover")
}

#[must_use]
pub fn stop_cover() -> ServiceCall {
    ServiceCall::new(DOMAIN, "stop_cover")
}

/// Stops a moving cover that supports stopping; else opens a closed or closing one,
/// closes a fully open or opening one, and moves one stopped part way opposite to its last move.
#[must_use]
pub fn toggle() -> ServiceCall {
    ServiceCall::new(DOMAIN, "toggle")
}

#[must_use]
pub fn set_cover_position(position: Position) -> ServiceCall {
    ServiceCall {
        data: position_data(position),
        ..ServiceCall::new(DOMAIN, "set_cover_position")
    }
}

pub(super) fn position_data(position: Position) -> ServiceData {
    ServiceData::new().integer(POSITION, i64::from(position.as_percent()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AttributeValue;
    use crate::domain::UNKNOWN;
    use bmc_wasm_sdk::wasm_test;

    fn cover(state: &str, attributes: Vec<(&str, AttributeValue)>) -> Entity {
        Entity::tracked(state, attributes, ATTRIBUTES)
    }

    fn at(state: &str, position: f64) -> Entity {
        cover(
            state,
            vec![(CURRENT_POSITION, AttributeValue::Number(position))],
        )
    }

    fn assumed(state: &str) -> Entity {
        cover(state, vec![(ASSUMED_STATE, AttributeValue::Bool(true))])
    }

    #[wasm_test]
    fn each_feature_is_read_from_its_own_bit() {
        let with_bits = |bits| {
            features(&cover(
                "open",
                vec![(SUPPORTED_FEATURES, AttributeValue::Number(bits))],
            ))
        };
        let only = |feature: fn(&mut Features)| {
            let mut features = Features::default();
            feature(&mut features);
            features
        };
        assert_eq!(with_bits(1.0), only(|f| f.open = true));
        assert_eq!(with_bits(2.0), only(|f| f.close = true));
        assert_eq!(with_bits(4.0), only(|f| f.set_position = true));
        assert_eq!(with_bits(8.0), only(|f| f.stop = true));
        assert_eq!(
            with_bits(16.0 + 32.0 + 64.0 + 128.0),
            Features::default(),
            "tilt"
        );
        assert_eq!(features(&cover("open", vec![])), Features::default());
    }

    #[wasm_test]
    fn the_position_is_whole_percent_within_0_and_100() {
        let read = |number| position(&at("open", number)).map(Position::as_percent);
        assert_eq!(read(42.4), Some(42));
        assert_eq!(read(42.6), Some(43));
        assert_eq!(read(130.0), Some(100));
        assert_eq!(read(-5.0), Some(0));
        assert_eq!(position(&cover("open", vec![])), None);
    }

    #[wasm_test]
    fn a_position_from_a_percentage_stops_at_fully_open() {
        assert_eq!(Position::from_percent(42).as_percent(), 42);
        assert_eq!(Position::from_percent(255), Position::FULLY_OPEN);
    }

    #[wasm_test]
    fn a_reported_position_is_judged_at_its_ends_once_rounded() {
        assert!(position(&at("open", 99.6)).is_some_and(Position::is_fully_open));
        assert!(position(&at("closed", 0.4)).is_some_and(Position::is_closed));
        assert!(!can_open(&at("open", 99.6)));
        assert!(!can_close(&at("closed", 0.4)));
    }

    #[wasm_test]
    fn only_the_four_cover_states_read_as_one() {
        let read = |text| state(&cover(text, vec![]));
        assert_eq!(read("open"), Some(State::Open));
        assert_eq!(read("closed"), Some(State::Closed));
        assert_eq!(read("opening"), Some(State::Opening));
        assert_eq!(read("closing"), Some(State::Closing));
        for other in [UNKNOWN, UNAVAILABLE, "on"] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[wasm_test]
    fn the_device_class_is_read_from_a_tracked_attribute() {
        let class = |name: &str| {
            device_class(&cover(
                "open",
                vec![(DEVICE_CLASS, AttributeValue::Text(name.to_owned()))],
            ))
        };
        assert_eq!(class("garage"), Some(DeviceClass::Garage));
        assert_eq!(class("awning"), Some(DeviceClass::Awning));
        assert_eq!(class("water"), None, "a valve's");
        assert_eq!(device_class(&cover("open", vec![])), None);
    }

    #[wasm_test]
    fn a_cover_opens_unless_its_position_says_fully_open_or_it_is_opening() {
        assert!(!can_open(&at("open", 100.0)));
        assert!(can_open(&at("open", 42.0)));
        assert!(can_open(&at("closed", 0.0)));
        assert!(
            can_open(&cover("open", vec![])),
            "only the position tells a cover fully open"
        );
        assert!(!can_open(&at("opening", 42.0)));
        assert!(can_open(&at("closing", 42.0)));
    }

    #[wasm_test]
    fn a_cover_closes_unless_it_is_fully_closed_or_closing() {
        assert!(!can_close(&at("closed", 0.0)));
        assert!(can_close(&at("open", 42.0)));
        assert!(
            can_close(&at("closed", 10.0)),
            "the position wins over the state"
        );
        assert!(!can_close(&cover("closed", vec![])));
        assert!(can_close(&cover("open", vec![])));
        assert!(!can_close(&at("closing", 42.0)));
        assert!(can_close(&at("opening", 42.0)));
    }

    #[wasm_test]
    fn an_assumed_state_offers_every_command() {
        assert!(can_open(&assumed("opening")));
        assert!(can_close(&assumed("closed")));
    }

    #[wasm_test]
    fn nothing_is_offered_to_a_cover_that_cannot_be_reached() {
        for entity in [cover(UNAVAILABLE, vec![]), assumed(UNAVAILABLE)] {
            assert!(!can_open(&entity));
            assert!(!can_close(&entity));
            assert!(!can_stop(&entity));
        }
        assert!(
            can_stop(&cover(UNKNOWN, vec![])),
            "a cover in no known state"
        );
        assert!(can_stop(&at("closed", 0.0)), "even a cover standing still");
    }

    #[wasm_test]
    fn each_command_calls_its_cover_service() {
        let services = [
            (open_cover(), "open_cover"),
            (close_cover(), "close_cover"),
            (stop_cover(), "stop_cover"),
            (toggle(), "toggle"),
        ];
        for (call, service) in services {
            assert_eq!(call, ServiceCall::new("cover", service));
        }
    }

    #[wasm_test]
    fn a_position_is_sent_in_whole_percent() {
        let call = set_cover_position(Position::from_percent(42));
        assert_eq!((call.domain, call.service), ("cover", "set_cover_position"));
        assert_eq!(call.data, ServiceData::new().integer("position", 42));
    }
}
