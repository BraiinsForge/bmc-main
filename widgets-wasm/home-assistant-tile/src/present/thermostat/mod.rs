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

//! Thermostats, a presenter for each domain, sharing the target row and the mode row.

pub mod climate;
pub mod humidifier;
mod modes;
mod target;
mod temperatures;
pub mod water_heater;

use bmc_wasm_sdk::figure::{Digits, Figure};
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::typography::EMDASH;
use bmc_wasm_sdk::*;
use home_assistant::domain::temperature::Unit;
use home_assistant::format::{trimmed_decimals, with_unit};
use home_assistant::{Entity, ServiceCall};

use self::modes::{Modes, RowMode};
use self::target::Target;
use crate::interaction::pending::{Request, Slot};
use crate::present::{Context, Presenter};
use crate::view::blocks::chips::Chips;
use crate::view::blocks::stepper::Stepper;
use crate::view::style::Icon;
use crate::view::touches::Touches;

pub const TARGET: Slot = Slot::new("target");
pub const MODE: Slot = Slot::new("mode");
pub const TOGGLE: Slot = Slot::new("toggle");

/// The frontend shows a current temperature or humidity to one decimal at most.
const CURRENT_MAX_DECIMALS: u32 = 1;

/// The domains a thermostat's tile shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Climate,
    WaterHeater,
    Humidifier,
}

impl Kind {
    /// The frontend's icon for the domain at rest.
    pub(in crate::present) fn icon(self) -> Icon {
        match self {
            Self::Climate => climate::ICON,
            Self::WaterHeater => water_heater::ICON,
            Self::Humidifier => humidifier::ICON,
        }
    }

    /// Whether its tile shows temperatures, in the unit the glue looks up.
    pub(in crate::present) fn reads_temperature_unit(self) -> bool {
        match self {
            Self::Climate | Self::WaterHeater => true,
            Self::Humidifier => false,
        }
    }

    /// `entity`'s tile, its temperatures in `unit`.
    pub(in crate::present) fn tile(
        self,
        entity: &Entity,
        context: &Context,
        unit: Option<Unit>,
    ) -> Box<dyn Presenter> {
        match self {
            Self::Climate => Box::new(climate::Tile::new(
                &climate::State::read(entity, unit),
                context,
            )),
            Self::WaterHeater => Box::new(water_heater::Tile::new(
                &water_heater::State::read(entity, unit),
                context,
            )),
            Self::Humidifier => Box::new(humidifier::Tile::new(
                &humidifier::State::read(entity),
                context,
            )),
        }
    }
}

/// A current temperature or humidity as the frontend writes it, in `unit`.
fn current_text(current: f64, unit: Option<&str>) -> String {
    with_unit(
        written(current, trimmed_decimals(current, CURRENT_MAX_DECIMALS)),
        unit,
    )
}

/// `value` to `decimals` places as the language writes it, or a dash where it cannot.
fn written(value: f64, decimals: u32) -> String {
    let decimals = usize::try_from(decimals).unwrap_or(usize::MAX);
    Figure::number(value, Digits::Decimals(decimals))
        .format_text()
        .unwrap_or_else(|| EMDASH.to_owned())
}

/// A row of blocks under the heading, in the order a card with less room drops them from the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Target,
    Modes,
}

/// The rows a card has room for, how wide they are, and whether their blocks take a touch.
#[derive(Debug, Clone, PartialEq)]
struct Rows {
    shown: Vec<Row>,
    width: f32,
    can_act: bool,
}

impl Rows {
    /// Of a target row and a mode row, those the tile has and `context`'s card has room for.
    fn new(context: &Context, target: bool, modes: bool) -> Self {
        let (shown, width) = context
            .room
            .fit([(Row::Target, target), (Row::Modes, modes)]);
        Self {
            shown,
            width,
            can_act: context.can_act(),
        }
    }

    fn shows(&self, row: Row) -> bool {
        self.shown.contains(&row)
    }

    fn target(&self, target: Option<&Target>) -> Option<Stepper> {
        target
            .filter(|_| self.shows(Row::Target))
            .map(|target| target.stepper(self.can_act, self.width))
    }

    /// What a finger lifted from the target row asks for through `call`.
    fn target_asked(
        &self,
        target: Option<&Target>,
        touches: &Touches,
        call: impl FnOnce(f64, u32) -> ServiceCall,
    ) -> Option<Request> {
        let sign = self.target(target)?.touched(touches)?;
        target?.asked(sign, call)
    }

    fn modes<'m, M>(&self, modes: Option<&'m Modes<M>>) -> Option<&'m Modes<M>> {
        modes.filter(|_| self.shows(Row::Modes))
    }

    fn mode_chips<M: RowMode>(&self, modes: Option<&Modes<M>>) -> Option<Chips> {
        self.modes(modes)?.chips(self.can_act, self.width)
    }

    fn mode_picker<M: RowMode>(&self, modes: Option<&Modes<M>>) -> Option<Stepper> {
        self.modes(modes)?.picker(self.can_act, self.width)
    }

    /// What a finger lifted from the mode row asks for through `call`.
    fn mode_asked<M: RowMode>(
        &self,
        modes: Option<&Modes<M>>,
        touches: &Touches,
        call: impl FnOnce(&M) -> ServiceCall,
    ) -> Option<Request> {
        self.modes(modes)?
            .asked(touches, self.can_act, self.width, call)
    }

    /// Each row's block, the target row's as `target` draws it.
    fn view<M: RowMode>(
        &self,
        target: impl Fn() -> Option<Node>,
        modes: Option<&Modes<M>>,
        touches: &Touches,
    ) -> Vec<Node> {
        self.shown
            .iter()
            .filter_map(|row| match row {
                Row::Target => target(),
                Row::Modes => self
                    .mode_chips(modes)
                    .map(|chips| chips.view(touches))
                    .or_else(|| self.mode_picker(modes).map(|picker| picker.view(touches))),
            })
            .collect()
    }
}
