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

//! Temperatures in the unit Home Assistant is configured with, and how far a target moves at a time in it.

use bmc_wasm_sdk::*;
use home_assistant::Entity;
use home_assistant::domain::temperature;
use home_assistant::format::{trimmed_decimals, with_unit};

use super::target::Step;
use crate::present::TemperatureUnit;

/// Home Assistant reports a temperature rounded to the entity's precision: whole, halves or tenths.
const REPORTED_DECIMALS: u32 = 1;

/// Home Assistant's temperature unit, and how far a target moves at a time in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Temperatures {
    pub unit: Option<String>,
    pub step: Step,
}

impl Temperatures {
    /// `entity`'s, in `unit`; none while the unit is on its way, so no temperature shows and nothing steps.
    pub(super) fn of(entity: &Entity, unit: &TemperatureUnit) -> Option<Self> {
        match unit {
            TemperatureUnit::Awaiting => None,
            TemperatureUnit::Known(unit) => {
                let size = temperature::target_step(entity, unit.as_deref());
                Some(Self {
                    step: Step {
                        size,
                        decimals: trimmed_decimals(size, f64::DIGITS),
                    },
                    unit: unit.clone(),
                })
            }
        }
    }

    pub(super) fn text(&self, value: f64, decimals: u32) -> String {
        with_unit(format_number!(value, decimals), self.unit.as_deref())
    }

    /// The places a target is shown and sent with: as many as its step has.
    pub(super) fn decimals(&self) -> u32 {
        self.step.decimals
    }

    /// The places a range is held and sent with: at least as many as Home Assistant reports,
    /// so the end − and + did not move goes back as it came, even where the step has fewer.
    pub(super) fn range_decimals(&self) -> u32 {
        self.decimals().max(REPORTED_DECIMALS)
    }

    pub(super) fn current(&self, current: f64) -> String {
        super::current_text(current, self.unit.as_deref())
    }
}
