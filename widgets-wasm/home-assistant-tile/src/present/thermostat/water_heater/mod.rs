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

//! Water heaters: the card turns one off and on where Home Assistant can; its rows step the target and pick
//! the operation mode, as far as the card has room, and a fullscreen card shows the current temperature large.

use bmc_wasm_sdk::typography::{EMDASH, unbroken};
use bmc_wasm_sdk::*;
use home_assistant::Entity;
use home_assistant::domain::Bounds;
use home_assistant::domain::temperature::{self, Unit};
use home_assistant::domain::water_heater::{self, Features, OperationMode};

use super::modes::{Look, Modes, Offered, RowMode};
use super::target::{Steps, Target};
use super::temperatures::Temperatures;
use super::{MODE, Rows, TARGET, TOGGLE};
use crate::interaction::pending::{Pending, Request};
use crate::present::{CardAction, Context, Outcome, Presenter, card, card_action};
use crate::view::blocks::badge::{Disc, Mark};
use crate::view::card::{Card, Line, Reading, StateDisplay};
use crate::view::icons::{CIRCLE_MEDIUM, LEAF, LIGHTNING_BOLT, POWER, ROCKET_LAUNCH};
use crate::view::style::{Accent, Icon};
use crate::view::touches::Touches;

/// The frontend's tile lists the modes it knows in this order, off first.
const MODE_ORDER: [OperationMode; 7] = [
    OperationMode::Off,
    OperationMode::HighDemand,
    OperationMode::Performance,
    OperationMode::Eco,
    OperationMode::HeatPump,
    OperationMode::Gas,
    OperationMode::Electric,
];

const WATER_BOILER: Svg = include_svg!("assets/mdi/water-boiler.svg");
const WATER_BOILER_OFF: Svg = include_svg!("assets/mdi/water-boiler-off.svg");
const FIRE_CIRCLE: Svg = include_svg!("assets/mdi/fire-circle.svg");
const HEAT_WAVE: Svg = include_svg!("assets/mdi/heat-wave.svg");
const FINANCE: Svg = include_svg!("assets/mdi/finance.svg");
/// The frontend's icon for a water heater at rest.
pub(super) const ICON: Icon = Icon(&WATER_BOILER);

/// What the tile reads of a water heater.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// None in `unknown`.
    pub mode: Option<OperationMode>,
    pub modes: Vec<OperationMode>,
    pub current: Option<f64>,
    pub target: Option<f64>,
    pub bounds: Bounds,
    pub features: Features,
    /// None while the unit is on its way: no temperature shows, and nothing steps.
    pub temperatures: Option<Temperatures>,
}

impl State {
    #[must_use]
    pub fn read(entity: &Entity, unit: Option<Unit>) -> Self {
        Self {
            mode: water_heater::operation_mode(entity),
            modes: water_heater::operation_modes(entity),
            current: temperature::current_temperature(entity),
            target: temperature::target_temperature(entity),
            bounds: temperature::bounds(entity),
            features: Features::of(entity),
            temperatures: Temperatures::of(entity, unit),
        }
    }
}

/// One frame of a water heater's tile.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    card: Card,
    card_action: CardAction,
    reading: Reading,
    rows: Rows,
    target: Option<Target>,
    modes: Option<Modes<OperationMode>>,
}

impl Tile {
    /// `state` with what the user asked for laid over it.
    #[must_use]
    pub fn new(state: &State, context: &Context) -> Self {
        let pending = context.pending;
        // The rows show a mode asked for at once; the heading tells the one Home Assistant reports.
        let mode = pending
            .choice(MODE)
            .map(OperationMode::of)
            .or_else(|| state.mode.clone());
        let target = target(state, mode.as_ref(), pending);
        let offered = if state.features.modes() {
            ordered(&state.modes)
                .into_iter()
                .map(|offered| Offered {
                    look: look(&offered),
                    mode: offered,
                })
                .collect()
        } else {
            Vec::new()
        };
        let modes = Modes::new(offered, mode.as_ref(), pending.asked_by_taps(MODE));
        let rows = Rows::new(context, target.is_some(), modes.is_some());

        let reported = state.mode.as_ref();
        let off = reported == Some(&OperationMode::Off);
        let card_action = if state.features.turns_on_and_off() && context.gesture.can_fire() {
            // As a switch in no known position, one in no known mode turns on.
            let running = reported.is_some_and(|mode| *mode != OperationMode::Off);
            let call = if running {
                water_heater::turn_off()
            } else {
                water_heater::turn_on()
            };
            card_action(
                context,
                !pending.asked(TOGGLE),
                Request::no_value(TOGGLE, call).superseding(&[TARGET, MODE]),
            )
        } else {
            CardAction::None
        };
        let display = StateDisplay {
            line: Some(Line::State(
                reported.map_or_else(|| "Unknown".to_owned(), mode_label),
            )),
            color: reported.and_then(mode_accent),
            icon: if off { Icon(&WATER_BOILER_OFF) } else { ICON },
            disc: match reported {
                Some(OperationMode::Off) | None => Disc::Bare,
                Some(_) => Disc::Tinted,
            },
            mark: reported.is_none().then_some(Mark::Unknown),
        };
        Self {
            card: card(context, display, &card_action),
            card_action,
            reading: state
                .current
                .zip(state.temperatures.as_ref())
                .map_or_else(Reading::none, |(current, temperatures)| {
                    Reading::Words(unbroken(temperatures.current(current)))
                }),
            rows,
            target,
            modes,
        }
    }

    /// What a finger lifted from the target or the mode row asks of Home Assistant.
    fn asked(&self, touches: &Touches) -> Option<Request> {
        self.rows
            .target_asked(self.target.as_ref(), touches, water_heater::set_temperature)
            .or_else(|| {
                self.rows.mode_asked(
                    self.modes.as_ref(),
                    touches,
                    water_heater::set_operation_mode,
                )
            })
    }
}

impl Presenter for Tile {
    fn view(&self, touches: &Touches) -> Node {
        let target = || {
            self.rows
                .target(self.target.as_ref())
                .map(|stepper| stepper.view(touches))
        };
        let rows = self.rows.view(target, self.modes.as_ref(), touches);
        self.card.reading_over_rows(&self.reading, rows, touches)
    }

    fn touched(&self, touches: &Touches) -> Option<Outcome> {
        self.asked(touches).map(Outcome::Request)
    }

    fn card_action(&self) -> CardAction {
        self.card_action.clone()
    }
}

/// The target row, or none for a water heater without a target.
/// One that is off shows _Off_.
fn target(state: &State, mode: Option<&OperationMode>, pending: &Pending) -> Option<Target> {
    if !state.features.target() {
        return None;
    }
    if mode == Some(&OperationMode::Off) {
        return Some(Target::Shows(mode_label(&OperationMode::Off)));
    }
    let Some(temperatures) = &state.temperatures else {
        return Some(Target::Shows(EMDASH.to_owned()));
    };
    let steps = Steps::shown(
        pending,
        state.target,
        temperatures.step,
        state.bounds,
        |value| temperatures.text(value, temperatures.decimals()),
    );
    Some(steps.map_or_else(|| Target::Shows(EMDASH.to_owned()), Target::Steps))
}

/// `offered` in the frontend's order; a mode Home Assistant does not define follows, as the entity lists it.
fn ordered(offered: &[OperationMode]) -> Vec<OperationMode> {
    MODE_ORDER
        .iter()
        .filter(|known| offered.contains(known))
        .chain(
            offered
                .iter()
                .filter(|mode| matches!(mode, OperationMode::Other(_))),
        )
        .cloned()
        .collect()
}

impl RowMode for OperationMode {
    fn name(&self) -> &str {
        OperationMode::name(self)
    }

    fn turns_off(&self) -> bool {
        *self == OperationMode::Off
    }
}

fn look(mode: &OperationMode) -> Look {
    Look {
        label: mode_label(mode),
        icon: mode_icon(mode),
        accent: mode_accent(mode),
    }
}

/// As Home Assistant's water heater strings name each mode; one it does not define, by its own name.
fn mode_label(mode: &OperationMode) -> String {
    match mode {
        OperationMode::Off => "Off",
        OperationMode::Eco => "Eco",
        OperationMode::Electric => "Electric",
        OperationMode::Gas => "Gas",
        OperationMode::HeatPump => "Heat pump",
        OperationMode::HighDemand => "High demand",
        OperationMode::Performance => "Performance",
        OperationMode::Other(name) => name,
    }
    .to_owned()
}

/// The frontend's icon for a mode; a mode it has none for gets a dot, so a row of icons never falls back to labels.
fn mode_icon(mode: &OperationMode) -> Icon {
    Icon(match mode {
        OperationMode::Off => &POWER,
        OperationMode::Eco => &LEAF,
        OperationMode::Electric => &LIGHTNING_BOLT,
        OperationMode::Gas => &FIRE_CIRCLE,
        OperationMode::HeatPump => &HEAT_WAVE,
        OperationMode::HighDemand => &FINANCE,
        OperationMode::Performance => &ROCKET_LAUNCH,
        OperationMode::Other(_) => &CIRCLE_MEDIUM,
    })
}

/// The frontend's colour for a mode; none for off, which is drawn inactive, and amber for one it does not define,
/// as any active state without a colour of its own.
fn mode_accent(mode: &OperationMode) -> Option<Accent> {
    match mode {
        OperationMode::Off => None,
        OperationMode::Eco => Some(Accent::Green),
        OperationMode::Electric | OperationMode::Gas | OperationMode::HeatPump => {
            Some(Accent::Orange)
        }
        OperationMode::Performance | OperationMode::HighDemand => Some(Accent::DeepOrange),
        OperationMode::Other(_) => Some(Accent::Amber),
    }
}

#[cfg(test)]
mod tests;
