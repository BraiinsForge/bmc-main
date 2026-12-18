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

//! Thermostats and other climate devices: the HVAC mode they are in, what they are doing,
//! the temperatures they report and aim for, and the services that change them.
//!
//! Temperatures are in the unit Home Assistant is configured with,
//! which the widget reads from the configuration, as the frontend does.

use super::temperature::{
    self, CURRENT_TEMPERATURE, MAX_TEMP, MIN_TEMP, TARGET_TEMP_STEP, TEMPERATURE,
};
use super::{SUPPORTED_FEATURES, feature_bits, known_state, listed};
use crate::{Entity, ServiceCall, ServiceData};

pub(super) const DOMAIN: &str = "climate";
const TARGET_TEMP_LOW: &str = "target_temp_low";
const TARGET_TEMP_HIGH: &str = "target_temp_high";
const HVAC_ACTION: &str = "hvac_action";
const HVAC_MODES: &str = "hvac_modes";
const HVAC_MODE: &str = "hvac_mode";
pub const ATTRIBUTES: &[&str] = &[
    CURRENT_TEMPERATURE,
    TEMPERATURE,
    TARGET_TEMP_LOW,
    TARGET_TEMP_HIGH,
    TARGET_TEMP_STEP,
    MIN_TEMP,
    MAX_TEMP,
    HVAC_ACTION,
    HVAC_MODES,
    SUPPORTED_FEATURES,
];

/// `ClimateEntityFeature`'s bits.
const TARGET_TEMPERATURE: u32 = 1;
const TARGET_TEMPERATURE_RANGE: u32 = 2;
const TURN_OFF: u32 = 128;
const TURN_ON: u32 = 256;

/// Which of the climate services an entity supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features(u32);

impl Features {
    #[must_use]
    pub fn of(climate: &Entity) -> Self {
        Self(feature_bits(climate))
    }

    /// One target temperature, set with [`set_temperature`].
    #[must_use]
    pub fn target(self) -> bool {
        self.has(TARGET_TEMPERATURE)
    }

    /// A low and a high target, which the entity reports in [`target_range`].
    #[must_use]
    pub fn range(self) -> bool {
        self.has(TARGET_TEMPERATURE_RANGE)
    }

    #[must_use]
    pub fn turns_on(self) -> bool {
        self.has(TURN_ON)
    }

    #[must_use]
    pub fn turns_off(self) -> bool {
        self.has(TURN_OFF)
    }

    fn has(self, bit: u32) -> bool {
        self.0 & bit != 0
    }
}

/// How the device is set to run: the entity's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HvacMode {
    Off,
    Heat,
    Cool,
    /// Heats or cools to stay between a low and a high target.
    HeatCool,
    /// Follows a schedule or the device's own logic.
    Auto,
    Dry,
    FanOnly,
}

impl HvacMode {
    /// The mode Home Assistant names `name`; none for a name it does not define.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Self::Off),
            "heat" => Some(Self::Heat),
            "cool" => Some(Self::Cool),
            "heat_cool" => Some(Self::HeatCool),
            "auto" => Some(Self::Auto),
            "dry" => Some(Self::Dry),
            "fan_only" => Some(Self::FanOnly),
            _ => None,
        }
    }

    /// Its name in Home Assistant's states and services.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Heat => "heat",
            Self::Cool => "cool",
            Self::HeatCool => "heat_cool",
            Self::Auto => "auto",
            Self::Dry => "dry",
            Self::FanOnly => "fan_only",
        }
    }
}

/// What the device is doing now, which in a mode such as heat may be nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HvacAction {
    Off,
    Preheating,
    Heating,
    Defrosting,
    Cooling,
    Drying,
    Fan,
    Idle,
}

impl HvacAction {
    fn of(name: &str) -> Option<Self> {
        match name {
            "off" => Some(Self::Off),
            "preheating" => Some(Self::Preheating),
            "heating" => Some(Self::Heating),
            "defrosting" => Some(Self::Defrosting),
            "cooling" => Some(Self::Cooling),
            "drying" => Some(Self::Drying),
            "fan" => Some(Self::Fan),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }
}

/// None before the first state, while the entity cannot be reached, or in a mode Home Assistant does not define.
#[must_use]
pub fn hvac_mode(climate: &Entity) -> Option<HvacMode> {
    known_state(climate).and_then(HvacMode::of)
}

/// The modes the entity offers, as it lists them, without repeats or names Home Assistant does not define.
#[must_use]
pub fn hvac_modes(climate: &Entity) -> Vec<HvacMode> {
    listed(climate, HVAC_MODES, HvacMode::of)
}

/// None for an entity that does not report what it is doing, or reports an action Home Assistant does not define.
#[must_use]
pub fn hvac_action(climate: &Entity) -> Option<HvacAction> {
    climate.text(HVAC_ACTION).and_then(HvacAction::of)
}

/// A low and a high target, as an entity in [`HvacMode::HeatCool`] reports them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetRange {
    pub low: f64,
    pub high: f64,
}

/// None unless the entity reports both ends.
#[must_use]
pub fn target_range(climate: &Entity) -> Option<TargetRange> {
    Some(TargetRange {
        low: climate.number(TARGET_TEMP_LOW)?,
        high: climate.number(TARGET_TEMP_HIGH)?,
    })
}

/// The one target set to `temperature`, written with `decimals` places.
#[must_use]
pub fn set_temperature(temperature: f64, decimals: u32) -> ServiceCall {
    temperature::set_temperature(DOMAIN, temperature, decimals)
}

/// Both ends of the range set at once, written with `decimals` places.
#[must_use]
pub fn set_temperature_range(range: TargetRange, decimals: u32) -> ServiceCall {
    ServiceCall {
        data: ServiceData::new()
            .decimal(TARGET_TEMP_LOW, range.low, decimals)
            .decimal(TARGET_TEMP_HIGH, range.high, decimals),
        ..ServiceCall::new(DOMAIN, "set_temperature")
    }
}

#[must_use]
pub fn set_hvac_mode(mode: HvacMode) -> ServiceCall {
    ServiceCall {
        data: ServiceData::new().text(HVAC_MODE, mode.name()),
        ..ServiceCall::new(DOMAIN, "set_hvac_mode")
    }
}

/// Off from any other mode; from off, the mode `climate.turn_on` picks, not the one the entity was in.
/// Unless the integration picks its own, that is the other mode of an entity with two,
/// else the first of heat/cool, heat and cool it offers.
#[must_use]
pub fn toggle() -> ServiceCall {
    ServiceCall::new(DOMAIN, "toggle")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AttributeValue;
    use crate::domain::Bounds;
    use bmc_wasm_sdk::wasm_test;

    fn climate(state: &str, attributes: Vec<(&str, AttributeValue)>) -> Entity {
        Entity::tracked(state, attributes, ATTRIBUTES)
    }

    fn number(name: &str, value: f64) -> (&str, AttributeValue) {
        (name, AttributeValue::Number(value))
    }

    fn names(names: &[&str]) -> AttributeValue {
        AttributeValue::List(names.iter().map(|name| (*name).to_owned()).collect())
    }

    #[wasm_test]
    fn the_temperatures_read_through_the_attributes_the_domain_tracks() {
        let entity = climate(
            "heat",
            vec![
                number(CURRENT_TEMPERATURE, 48.0),
                number(TEMPERATURE, 52.0),
                number(TARGET_TEMP_STEP, 0.5),
                number(MIN_TEMP, 40.0),
                number(MAX_TEMP, 65.0),
            ],
        );
        assert_eq!(temperature::current_temperature(&entity), Some(48.0));
        assert_eq!(temperature::target_temperature(&entity), Some(52.0));
        assert_eq!(
            temperature::target_step(&entity, temperature::Unit::Celsius),
            0.5
        );
        assert_eq!(
            temperature::bounds(&entity),
            Bounds {
                min: Some(40.0),
                max: Some(65.0)
            }
        );
    }

    #[wasm_test]
    fn features_come_from_the_bits() {
        let features =
            |bits| Features::of(&climate("heat", vec![number(SUPPORTED_FEATURES, bits)]));
        let thermostat = features(385.0);
        assert!(thermostat.target(), "target temperature");
        assert!(!thermostat.range());
        assert!(thermostat.turns_on() && thermostat.turns_off());
        let ranged = features(2.0);
        assert!(ranged.range() && !ranged.target());
        assert!(!ranged.turns_on() && !ranged.turns_off());
    }

    #[wasm_test]
    fn the_mode_is_the_state_and_unknown_or_unreachable_is_none() {
        let mode = |state| hvac_mode(&climate(state, vec![]));
        assert_eq!(mode("heat"), Some(HvacMode::Heat));
        assert_eq!(mode("heat_cool"), Some(HvacMode::HeatCool));
        assert_eq!(mode("fan_only"), Some(HvacMode::FanOnly));
        for none in ["unknown", "unavailable", "boost"] {
            assert_eq!(mode(none), None, "{none}");
        }
    }

    #[wasm_test]
    fn every_mode_reads_back_from_its_name() {
        for mode in [
            HvacMode::Off,
            HvacMode::Heat,
            HvacMode::Cool,
            HvacMode::HeatCool,
            HvacMode::Auto,
            HvacMode::Dry,
            HvacMode::FanOnly,
        ] {
            assert_eq!(HvacMode::of(mode.name()), Some(mode));
        }
    }

    #[wasm_test]
    fn the_modes_offered_keep_the_entitys_order_without_repeats_or_unknown_names() {
        let entity = climate(
            "heat",
            vec![(HVAC_MODES, names(&["heat", "off", "boost", "heat", "auto"]))],
        );
        assert_eq!(
            hvac_modes(&entity),
            [HvacMode::Heat, HvacMode::Off, HvacMode::Auto]
        );
        assert!(hvac_modes(&climate("heat", vec![])).is_empty());
    }

    #[wasm_test]
    fn the_action_is_read_when_reported() {
        let action = |name: &str| {
            hvac_action(&climate(
                "heat",
                vec![(HVAC_ACTION, AttributeValue::Text(name.to_owned()))],
            ))
        };
        assert_eq!(action("heating"), Some(HvacAction::Heating));
        assert_eq!(action("idle"), Some(HvacAction::Idle));
        assert_eq!(action("sneezing"), None);
        assert_eq!(hvac_action(&climate("heat", vec![])), None);
    }

    #[wasm_test]
    fn a_range_needs_both_ends() {
        let low = number(TARGET_TEMP_LOW, 18.0);
        let high = number(TARGET_TEMP_HIGH, 24.0);
        assert_eq!(
            target_range(&climate("heat_cool", vec![low.clone(), high])),
            Some(TargetRange {
                low: 18.0,
                high: 24.0
            })
        );
        assert_eq!(target_range(&climate("heat_cool", vec![low])), None);
    }

    #[wasm_test]
    fn each_service_carries_its_own_data() {
        let target = set_temperature(21.5, 1);
        assert_eq!(
            (target.domain, target.service),
            ("climate", "set_temperature")
        );
        assert_eq!(
            target.data,
            ServiceData::new().decimal("temperature", 21.5, 1)
        );
        let range = set_temperature_range(
            TargetRange {
                low: 20.0,
                high: 24.5,
            },
            1,
        );
        assert_eq!(range.service, "set_temperature");
        assert_eq!(
            range.data,
            ServiceData::new()
                .decimal("target_temp_low", 20.0, 1)
                .decimal("target_temp_high", 24.5, 1)
        );
        let mode = set_hvac_mode(HvacMode::HeatCool);
        assert_eq!(mode.service, "set_hvac_mode");
        assert_eq!(mode.data, ServiceData::new().text("hvac_mode", "heat_cool"));
        assert_eq!(toggle().service, "toggle");
    }
}
