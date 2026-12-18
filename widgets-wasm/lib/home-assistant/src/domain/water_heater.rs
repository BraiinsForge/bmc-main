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

//! Water heaters: the operation mode they run in, the temperatures they report and aim for,
//! and the services that change them.

use super::temperature::{
    self, CURRENT_TEMPERATURE, MAX_TEMP, MIN_TEMP, TARGET_TEMP_STEP, TEMPERATURE,
};
use super::{SUPPORTED_FEATURES, feature_bits, known_state, listed};
use crate::{Entity, ServiceCall, ServiceData};

pub(super) const DOMAIN: &str = "water_heater";
const OPERATION_LIST: &str = "operation_list";
const OPERATION_MODE: &str = "operation_mode";
pub const ATTRIBUTES: &[&str] = &[
    CURRENT_TEMPERATURE,
    TEMPERATURE,
    TARGET_TEMP_STEP,
    MIN_TEMP,
    MAX_TEMP,
    OPERATION_LIST,
    SUPPORTED_FEATURES,
];

/// `WaterHeaterEntityFeature`'s bits.
const TARGET_TEMPERATURE: u32 = 1;
const OPERATION_MODES: u32 = 2;
const ON_OFF: u32 = 8;

/// Which of the water heater services an entity supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features(u32);

impl Features {
    #[must_use]
    pub fn of(water_heater: &Entity) -> Self {
        Self(feature_bits(water_heater))
    }

    /// A target temperature, set with [`set_temperature`].
    #[must_use]
    pub fn target(self) -> bool {
        self.has(TARGET_TEMPERATURE)
    }

    /// Operation modes, listed in [`operation_modes`] and set with [`set_operation_mode`].
    #[must_use]
    pub fn modes(self) -> bool {
        self.has(OPERATION_MODES)
    }

    /// [`turn_on`] and [`turn_off`].
    #[must_use]
    pub fn turns_on_and_off(self) -> bool {
        self.has(ON_OFF)
    }

    fn has(self, bit: u32) -> bool {
        self.0 & bit != 0
    }
}

/// How the water heater runs: the entity's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationMode {
    Off,
    Eco,
    Electric,
    Gas,
    HeatPump,
    HighDemand,
    Performance,
    /// A mode its integration names, which Home Assistant does not define.
    Other(String),
}

impl OperationMode {
    /// The mode Home Assistant names `name`.
    #[must_use]
    pub fn of(name: &str) -> Self {
        match name {
            "off" => Self::Off,
            "eco" => Self::Eco,
            "electric" => Self::Electric,
            "gas" => Self::Gas,
            "heat_pump" => Self::HeatPump,
            "high_demand" => Self::HighDemand,
            "performance" => Self::Performance,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Its name in Home Assistant's states and services.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Off => "off",
            Self::Eco => "eco",
            Self::Electric => "electric",
            Self::Gas => "gas",
            Self::HeatPump => "heat_pump",
            Self::HighDemand => "high_demand",
            Self::Performance => "performance",
            Self::Other(name) => name,
        }
    }
}

/// None before the first state, or while the entity cannot be reached.
#[must_use]
pub fn operation_mode(water_heater: &Entity) -> Option<OperationMode> {
    known_state(water_heater).map(OperationMode::of)
}

/// The modes the entity offers, as it lists them, without repeats.
#[must_use]
pub fn operation_modes(water_heater: &Entity) -> Vec<OperationMode> {
    listed(water_heater, OPERATION_LIST, |name| {
        Some(OperationMode::of(name))
    })
}

/// The target set to `temperature`, written with `decimals` places.
#[must_use]
pub fn set_temperature(temperature: f64, decimals: u32) -> ServiceCall {
    temperature::set_temperature(DOMAIN, temperature, decimals)
}

#[must_use]
pub fn set_operation_mode(mode: &OperationMode) -> ServiceCall {
    ServiceCall {
        data: ServiceData::new().text(OPERATION_MODE, mode.name()),
        ..ServiceCall::new(DOMAIN, "set_operation_mode")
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
    use crate::domain::Bounds;
    use bmc_wasm_sdk::wasm_test;

    fn water_heater(state: &str, attributes: Vec<(&str, AttributeValue)>) -> Entity {
        Entity::tracked(state, attributes, ATTRIBUTES)
    }

    #[wasm_test]
    fn the_temperatures_read_through_the_attributes_the_domain_tracks() {
        let number = |name, value| (name, AttributeValue::Number(value));
        let entity = water_heater(
            "eco",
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
        let features = |bits| {
            Features::of(&water_heater(
                "eco",
                vec![(SUPPORTED_FEATURES, AttributeValue::Number(bits))],
            ))
        };
        let all = features(11.0);
        assert!(all.target() && all.modes() && all.turns_on_and_off());
        let modes_only = features(2.0);
        assert!(modes_only.modes() && !modes_only.target() && !modes_only.turns_on_and_off());
    }

    #[wasm_test]
    fn the_mode_is_the_state_and_one_home_assistant_does_not_define_keeps_its_name() {
        let mode = |state| operation_mode(&water_heater(state, vec![]));
        assert_eq!(mode("heat_pump"), Some(OperationMode::HeatPump));
        assert_eq!(mode("off"), Some(OperationMode::Off));
        assert_eq!(
            mode("vacation"),
            Some(OperationMode::Other("vacation".to_owned()))
        );
        assert_eq!(mode("unknown"), None);
        assert_eq!(mode("unavailable"), None);
    }

    #[wasm_test]
    fn every_mode_reads_back_from_its_name() {
        for mode in [
            OperationMode::Off,
            OperationMode::Eco,
            OperationMode::Electric,
            OperationMode::Gas,
            OperationMode::HeatPump,
            OperationMode::HighDemand,
            OperationMode::Performance,
            OperationMode::Other("vacation".to_owned()),
        ] {
            assert_eq!(OperationMode::of(mode.name()), mode);
        }
    }

    #[wasm_test]
    fn the_modes_offered_keep_the_entitys_order_without_repeats() {
        let entity = water_heater(
            "eco",
            vec![(
                OPERATION_LIST,
                AttributeValue::List(
                    ["eco", "off", "vacation", "eco"]
                        .map(str::to_owned)
                        .to_vec(),
                ),
            )],
        );
        assert_eq!(
            operation_modes(&entity),
            [
                OperationMode::Eco,
                OperationMode::Off,
                OperationMode::Other("vacation".to_owned())
            ]
        );
        assert!(operation_modes(&water_heater("eco", vec![])).is_empty());
    }

    #[wasm_test]
    fn each_service_carries_its_own_data() {
        let target = set_temperature(52.5, 1);
        assert_eq!(
            (target.domain, target.service),
            ("water_heater", "set_temperature")
        );
        assert_eq!(
            target.data,
            ServiceData::new().decimal("temperature", 52.5, 1)
        );
        let mode = set_operation_mode(&OperationMode::HeatPump);
        assert_eq!(mode.service, "set_operation_mode");
        assert_eq!(
            mode.data,
            ServiceData::new().text("operation_mode", "heat_pump")
        );
        assert_eq!(turn_on().service, "turn_on");
        assert_eq!(turn_off().service, "turn_off");
    }
}
