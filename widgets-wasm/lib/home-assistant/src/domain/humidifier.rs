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

//! Humidifiers and dehumidifiers: whether they are on, what they are doing, the humidity they measure and
//! aim for, their mode, and the services that change them.

use super::{Bounds, SUPPORTED_FEATURES, feature_bits, listed};
use crate::{Entity, ServiceCall, ServiceData};

pub(super) const DOMAIN: &str = "humidifier";
const ACTION: &str = "action";
const CURRENT_HUMIDITY: &str = "current_humidity";
const HUMIDITY: &str = "humidity";
const MIN_HUMIDITY: &str = "min_humidity";
const MAX_HUMIDITY: &str = "max_humidity";
const TARGET_HUMIDITY_STEP: &str = "target_humidity_step";
const MODE: &str = "mode";
const AVAILABLE_MODES: &str = "available_modes";
pub const ATTRIBUTES: &[&str] = &[
    ACTION,
    CURRENT_HUMIDITY,
    HUMIDITY,
    MIN_HUMIDITY,
    MAX_HUMIDITY,
    TARGET_HUMIDITY_STEP,
    MODE,
    AVAILABLE_MODES,
    SUPPORTED_FEATURES,
];

/// `HumidifierEntityFeature`'s bits.
const MODES: u32 = 1;

/// Home Assistant's bounds for an entity that reports none.
const DEFAULT_MIN_HUMIDITY: f64 = 0.0;
const DEFAULT_MAX_HUMIDITY: f64 = 100.0;
/// The frontend's step for an entity without `target_humidity_step`.
const DEFAULT_STEP: f64 = 1.0;

/// Which of the humidifier services an entity supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features(u32);

impl Features {
    #[must_use]
    pub fn of(humidifier: &Entity) -> Self {
        Self(feature_bits(humidifier))
    }

    /// Modes, listed in [`modes`] and set with [`set_mode`].
    #[must_use]
    pub fn modes(self) -> bool {
        self.0 & MODES != 0
    }
}

/// What the device is doing now, which while on may be nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Humidifying,
    Drying,
    Idle,
    Off,
}

impl Action {
    fn of(name: &str) -> Option<Self> {
        match name {
            "humidifying" => Some(Self::Humidifying),
            "drying" => Some(Self::Drying),
            "idle" => Some(Self::Idle),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// How the device runs while on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Eco,
    Away,
    Boost,
    Comfort,
    Home,
    Sleep,
    Auto,
    Baby,
    /// A mode its integration names, which Home Assistant does not define.
    Other(String),
}

impl Mode {
    /// The mode Home Assistant names `name`.
    #[must_use]
    pub fn of(name: &str) -> Self {
        match name {
            "normal" => Self::Normal,
            "eco" => Self::Eco,
            "away" => Self::Away,
            "boost" => Self::Boost,
            "comfort" => Self::Comfort,
            "home" => Self::Home,
            "sleep" => Self::Sleep,
            "auto" => Self::Auto,
            "baby" => Self::Baby,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Its name in Home Assistant's attributes and services.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Normal => "normal",
            Self::Eco => "eco",
            Self::Away => "away",
            Self::Boost => "boost",
            Self::Comfort => "comfort",
            Self::Home => "home",
            Self::Sleep => "sleep",
            Self::Auto => "auto",
            Self::Baby => "baby",
            Self::Other(name) => name,
        }
    }
}

/// None for an entity that does not report what it is doing, or reports an action Home Assistant does not define.
#[must_use]
pub fn action(humidifier: &Entity) -> Option<Action> {
    humidifier.text(ACTION).and_then(Action::of)
}

/// The humidity where the device measures it, in %; none where it measures none.
#[must_use]
pub fn current_humidity(humidifier: &Entity) -> Option<f64> {
    humidifier.number(CURRENT_HUMIDITY)
}

/// The humidity it aims for, in %.
#[must_use]
pub fn target_humidity(humidifier: &Entity) -> Option<f64> {
    humidifier.number(HUMIDITY)
}

/// Home Assistant's 0 and 100 % for an end the entity does not report.
#[must_use]
pub fn bounds(humidifier: &Entity) -> Bounds {
    Bounds {
        min: Some(
            humidifier
                .number(MIN_HUMIDITY)
                .unwrap_or(DEFAULT_MIN_HUMIDITY),
        ),
        max: Some(
            humidifier
                .number(MAX_HUMIDITY)
                .unwrap_or(DEFAULT_MAX_HUMIDITY),
        ),
    }
}

/// How far the target moves at a time: the entity's `target_humidity_step`, else 1 %, as the frontend steps it;
/// rounded up to whole percent, as [`set_humidity`] sends no fractions.
#[must_use]
pub fn target_step(humidifier: &Entity) -> f64 {
    humidifier
        .number(TARGET_HUMIDITY_STEP)
        .filter(|step| *step > 0.0)
        .map_or(DEFAULT_STEP, f64::ceil)
}

/// None for an entity that reports no mode.
#[must_use]
pub fn mode(humidifier: &Entity) -> Option<Mode> {
    humidifier.text(MODE).map(Mode::of)
}

/// The modes the entity offers, as it lists them, without repeats.
#[must_use]
pub fn modes(humidifier: &Entity) -> Vec<Mode> {
    listed(humidifier, AVAILABLE_MODES, |name| Some(Mode::of(name)))
}

/// The target set to `humidity` %, rounded to the whole number Home Assistant takes.
#[must_use]
pub fn set_humidity(humidity: f64) -> ServiceCall {
    ServiceCall {
        data: ServiceData::new().decimal(HUMIDITY, humidity, 0),
        ..ServiceCall::new(DOMAIN, "set_humidity")
    }
}

#[must_use]
pub fn set_mode(mode: &Mode) -> ServiceCall {
    ServiceCall {
        data: ServiceData::new().text(MODE, mode.name()),
        ..ServiceCall::new(DOMAIN, "set_mode")
    }
}

#[must_use]
pub fn turn_on() -> ServiceCall {
    ServiceCall::new(DOMAIN, "turn_on")
}

#[must_use]
pub fn turn_off() -> ServiceCall {
    ServiceCall::new(DOMAIN, "turn_off")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AttributeValue;
    use bmc_wasm_sdk::wasm_test;

    fn humidifier(attributes: Vec<(&str, AttributeValue)>) -> Entity {
        Entity::tracked("on", attributes, ATTRIBUTES)
    }

    fn number(name: &str, value: f64) -> (&str, AttributeValue) {
        (name, AttributeValue::Number(value))
    }

    fn text(name: &'static str, value: &str) -> (&'static str, AttributeValue) {
        (name, AttributeValue::Text(value.to_owned()))
    }

    #[wasm_test]
    fn features_come_from_the_bits() {
        let features = |bits| Features::of(&humidifier(vec![number(SUPPORTED_FEATURES, bits)]));
        assert!(features(1.0).modes());
        assert!(!features(0.0).modes());
    }

    #[wasm_test]
    fn the_action_is_read_when_reported() {
        let action_of = |name| action(&humidifier(vec![text(ACTION, name)]));
        assert_eq!(action_of("humidifying"), Some(Action::Humidifying));
        assert_eq!(action_of("drying"), Some(Action::Drying));
        assert_eq!(action_of("sneezing"), None);
        assert_eq!(action(&humidifier(vec![])), None);
    }

    #[wasm_test]
    fn the_humidities_are_read_and_the_bounds_default_to_the_whole_scale() {
        let entity = humidifier(vec![
            number(CURRENT_HUMIDITY, 41.0),
            number(HUMIDITY, 45.0),
            number(MIN_HUMIDITY, 30.0),
        ]);
        assert_eq!(current_humidity(&entity), Some(41.0));
        assert_eq!(target_humidity(&entity), Some(45.0));
        assert_eq!(
            bounds(&entity),
            Bounds {
                min: Some(30.0),
                max: Some(100.0)
            }
        );
    }

    #[wasm_test]
    fn the_entitys_step_comes_first_and_a_whole_percent_stands_in() {
        assert_eq!(
            target_step(&humidifier(vec![number(TARGET_HUMIDITY_STEP, 5.0)])),
            5.0
        );
        assert_eq!(target_step(&humidifier(vec![])), 1.0);
        assert_eq!(
            target_step(&humidifier(vec![number(TARGET_HUMIDITY_STEP, 0.0)])),
            1.0,
            "a zero step is no step"
        );
        assert_eq!(
            target_step(&humidifier(vec![number(TARGET_HUMIDITY_STEP, 0.5)])),
            1.0,
            "Home Assistant takes no fraction of a percent"
        );
    }

    #[wasm_test]
    fn the_modes_offered_keep_the_entitys_order_without_repeats_and_the_mode_reads_back() {
        let entity = humidifier(vec![
            (
                AVAILABLE_MODES,
                AttributeValue::List(["eco", "turbo", "eco"].map(str::to_owned).to_vec()),
            ),
            text(MODE, "turbo"),
        ]);
        assert_eq!(modes(&entity), [Mode::Eco, Mode::Other("turbo".to_owned())]);
        assert_eq!(mode(&entity), Some(Mode::Other("turbo".to_owned())));
        for known in [
            Mode::Normal,
            Mode::Eco,
            Mode::Away,
            Mode::Boost,
            Mode::Comfort,
            Mode::Home,
            Mode::Sleep,
            Mode::Auto,
            Mode::Baby,
        ] {
            assert_eq!(Mode::of(known.name()), known);
        }
    }

    #[wasm_test]
    fn each_service_carries_its_own_data() {
        let target = set_humidity(45.4);
        assert_eq!(
            (target.domain, target.service),
            ("humidifier", "set_humidity")
        );
        assert_eq!(target.data, ServiceData::new().decimal("humidity", 45.4, 0));
        let mode = set_mode(&Mode::Eco);
        assert_eq!(mode.service, "set_mode");
        assert_eq!(mode.data, ServiceData::new().text("mode", "eco"));
        assert_eq!(turn_on().service, "turn_on");
        assert_eq!(turn_off().service, "turn_off");
    }
}
