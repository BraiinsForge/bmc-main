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

//! The temperatures climate entities and water heaters both report: the one the device measures,
//! the target, its bounds and its step, all in the unit Home Assistant is configured with.

use super::Bounds;
use crate::{Entity, ServiceCall, ServiceData};

pub(super) const CURRENT_TEMPERATURE: &str = "current_temperature";
pub(super) const TEMPERATURE: &str = "temperature";
pub(super) const TARGET_TEMP_STEP: &str = "target_temp_step";
pub(super) const MIN_TEMP: &str = "min_temp";
pub(super) const MAX_TEMP: &str = "max_temp";

/// The frontend's step for an entity without `target_temp_step`, in Celsius and in Fahrenheit.
const DEFAULT_STEP_CELSIUS: f64 = 0.5;
const DEFAULT_STEP_FAHRENHEIT: f64 = 1.0;

/// The units Home Assistant can be set to show temperatures in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Celsius,
    Fahrenheit,
}

impl Unit {
    /// The unit Home Assistant writes as `symbol`, as its configuration names it; none for any other.
    #[must_use]
    pub fn of(symbol: &str) -> Option<Self> {
        match symbol {
            "°C" => Some(Self::Celsius),
            "°F" => Some(Self::Fahrenheit),
            _ => None,
        }
    }

    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Fahrenheit => "°F",
        }
    }
}

/// The temperature where the device measures it; none where it measures none.
#[must_use]
pub fn current_temperature(entity: &Entity) -> Option<f64> {
    entity.number(CURRENT_TEMPERATURE)
}

/// The one target; none for an entity without one, or in a mode with none, such as off for some.
#[must_use]
pub fn target_temperature(entity: &Entity) -> Option<f64> {
    entity.number(TEMPERATURE)
}

#[must_use]
pub fn bounds(entity: &Entity) -> Bounds {
    Bounds {
        min: entity.number(MIN_TEMP),
        max: entity.number(MAX_TEMP),
    }
}

/// How far a target moves at a time: the entity's `target_temp_step`,
/// else the frontend's default for `unit`, Home Assistant's temperature unit.
#[must_use]
pub fn target_step(entity: &Entity, unit: Unit) -> f64 {
    // The frontend's `||` passes over a step of zero, as it does over none.
    entity
        .number(TARGET_TEMP_STEP)
        .filter(|step| *step > 0.0)
        .unwrap_or(match unit {
            Unit::Celsius => DEFAULT_STEP_CELSIUS,
            Unit::Fahrenheit => DEFAULT_STEP_FAHRENHEIT,
        })
}

/// `domain`'s `set_temperature` for the one target, written with `decimals` places.
pub(super) fn set_temperature(
    domain: &'static str,
    temperature: f64,
    decimals: u32,
) -> ServiceCall {
    ServiceCall {
        data: ServiceData::new().decimal(TEMPERATURE, temperature, decimals),
        ..ServiceCall::new(domain, "set_temperature")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AttributeValue;
    use bmc_wasm_sdk::wasm_test;

    const ATTRIBUTES: &[&str] = &[
        CURRENT_TEMPERATURE,
        TEMPERATURE,
        TARGET_TEMP_STEP,
        MIN_TEMP,
        MAX_TEMP,
    ];

    fn entity(attributes: Vec<(&str, AttributeValue)>) -> Entity {
        Entity::tracked("heat", attributes, ATTRIBUTES)
    }

    fn number(name: &str, value: f64) -> (&str, AttributeValue) {
        (name, AttributeValue::Number(value))
    }

    #[wasm_test]
    fn the_temperatures_are_read_from_tracked_attributes() {
        let entity = entity(vec![
            number(CURRENT_TEMPERATURE, 20.8),
            number(TEMPERATURE, 21.5),
            number(MIN_TEMP, 7.0),
            number(MAX_TEMP, 35.0),
        ]);
        assert_eq!(current_temperature(&entity), Some(20.8));
        assert_eq!(target_temperature(&entity), Some(21.5));
        assert_eq!(
            bounds(&entity),
            Bounds {
                min: Some(7.0),
                max: Some(35.0)
            }
        );
    }

    #[wasm_test]
    fn the_entitys_step_comes_first_and_the_units_default_stands_in() {
        let step = |reported: Option<f64>, unit| {
            let attributes = reported
                .map(|step| vec![number(TARGET_TEMP_STEP, step)])
                .unwrap_or_default();
            target_step(&entity(attributes), unit)
        };
        assert_eq!(step(Some(0.1), Unit::Celsius), 0.1);
        assert_eq!(step(None, Unit::Celsius), 0.5);
        assert_eq!(step(None, Unit::Fahrenheit), 1.0);
        assert_eq!(
            step(Some(0.0), Unit::Fahrenheit),
            1.0,
            "a zero step is no step"
        );
    }

    #[wasm_test]
    fn a_unit_reads_back_from_its_symbol_and_no_other_is_a_unit() {
        for unit in [Unit::Celsius, Unit::Fahrenheit] {
            assert_eq!(Unit::of(unit.symbol()), Some(unit));
        }
        assert_eq!(Unit::of("K"), None);
        assert_eq!(Unit::of(""), None);
    }
}
