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

//! Humidifiers and dehumidifiers: the card switches one on and off; its rows step the target humidity and
//! pick the mode, as far as the card has room, and a fullscreen card shows the current humidity large.

use bmc_wasm_sdk::typography::{EMDASH, unbroken};
use bmc_wasm_sdk::*;
use home_assistant::Entity;
use home_assistant::domain::humidifier::{self, Action, Features, Mode};
use home_assistant::domain::{Bounds, on_off};
use home_assistant::format::with_unit;

use super::modes::{Look, Modes, Offered, RowMode};
use super::target::{Step, Steps, Target};
use super::{MODE, Rows, TARGET, TOGGLE, current_text};
use crate::interaction::pending::{Pending, Request};
use crate::present::{CardAction, Context, Outcome, Position, Presenter, card, card_action};
use crate::view::blocks::badge::{Disc, Mark};
use crate::view::card::{Card, Line, Reading, StateDisplay};
use crate::view::icons::{CIRCLE_MEDIUM, HOME, LEAF, ROCKET_LAUNCH, WATER_PERCENT};
use crate::view::style::{Accent, Icon};
use crate::view::touches::Touches;

const PERCENT: &str = "%";
/// A target humidity in whole percent, as Home Assistant takes it and the library steps it.
const TARGET_DECIMALS: u32 = 0;
/// The frontend's colour for a humidifier that is on, a dehumidifier too.
const ON_ACCENT: Accent = Accent::Blue;

const AIR_HUMIDIFIER: Svg = include_svg!("assets/mdi/air-humidifier.svg");
const AIR_HUMIDIFIER_OFF: Svg = include_svg!("assets/mdi/air-humidifier-off.svg");
const ACCOUNT_ARROW_RIGHT: Svg = include_svg!("assets/mdi/account-arrow-right.svg");
const SOFA: Svg = include_svg!("assets/mdi/sofa.svg");
const POWER_SLEEP: Svg = include_svg!("assets/mdi/power-sleep.svg");
const REFRESH_AUTO: Svg = include_svg!("assets/mdi/refresh-auto.svg");
const BABY_CARRIAGE: Svg = include_svg!("assets/mdi/baby-carriage.svg");
/// The frontend's icon for a humidifier at rest.
pub(super) const ICON: Icon = Icon(&AIR_HUMIDIFIER);

/// What the tile reads of a humidifier.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub position: Position,
    pub action: Option<Action>,
    pub current: Option<f64>,
    pub target: Option<f64>,
    pub step: f64,
    pub bounds: Bounds,
    pub mode: Option<Mode>,
    pub modes: Vec<Mode>,
    pub features: Features,
}

impl State {
    #[must_use]
    pub fn read(entity: &Entity) -> Self {
        Self {
            position: Position::of(on_off(entity)),
            action: humidifier::action(entity),
            current: humidifier::current_humidity(entity),
            target: humidifier::target_humidity(entity),
            step: humidifier::target_step(entity),
            bounds: humidifier::bounds(entity),
            mode: humidifier::mode(entity),
            modes: humidifier::modes(entity),
            features: Features::of(entity),
        }
    }
}

/// One frame of a humidifier's tile.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    card: Card,
    card_action: CardAction,
    reading: Reading,
    rows: Rows,
    target: Target,
    modes: Option<Modes<Mode>>,
}

impl Tile {
    /// `state` with what the user asked for laid over it.
    #[must_use]
    pub fn new(state: &State, context: &Context) -> Self {
        let pending = context.pending;
        let flipped = pending.on(TOGGLE);
        let position = flipped.map_or(state.position, |on| Position::of(Some(on)));
        let mode = pending
            .choice(MODE)
            .map(Mode::of)
            .or_else(|| state.mode.clone());
        let target = target(state, position, pending);
        let offered = if state.features.modes() {
            state
                .modes
                .iter()
                .map(|offered| Offered {
                    mode: offered.clone(),
                    look: look(offered, position),
                })
                .collect()
        } else {
            Vec::new()
        };
        let modes = Modes::new(offered, mode.as_ref(), pending.asked_by_taps(MODE));
        let rows = Rows::new(context, true, modes.is_some());

        // Like a light's, a humidifier's tile set to neither tap nor hold is a status on purpose.
        let card_action = if context.gesture.can_fire() {
            card_action(context, true, turn(position != Position::On))
        } else {
            CardAction::None
        };
        let full = context.room.size == SizeVariant::Full;
        let current = state
            .current
            .map(|current| current_text(current, Some(PERCENT)));
        // A flip on its way tells the position asked for, not what the device reported doing before it.
        let action = state.action.filter(|_| flipped.is_none());
        let display = StateDisplay {
            line: Some(Line::State(line(
                action,
                position,
                current.as_deref().filter(|_| !full),
            ))),
            color: (position == Position::On).then_some(ON_ACCENT),
            icon: match position {
                Position::Off => Icon(&AIR_HUMIDIFIER_OFF),
                Position::On | Position::Unknown => ICON,
            },
            disc: match position {
                Position::On => Disc::Tinted,
                Position::Off | Position::Unknown => Disc::Bare,
            },
            mark: (position == Position::Unknown).then_some(Mark::Unknown),
        };
        Self {
            card: card(context, display, &card_action),
            card_action,
            reading: current
                .map_or_else(Reading::none, |current| Reading::Words(unbroken(current))),
            rows,
            target,
            modes,
        }
    }

    /// What a finger lifted from the target or the mode row asks of Home Assistant.
    fn asked(&self, touches: &Touches) -> Option<Request> {
        self.rows
            .target_asked(Some(&self.target), touches, |next, _| {
                humidifier::set_humidity(next)
            })
            .or_else(|| {
                self.rows
                    .mode_asked(self.modes.as_ref(), touches, humidifier::set_mode)
            })
    }
}

impl Presenter for Tile {
    fn view(&self, touches: &Touches) -> Node {
        let target = || {
            self.rows
                .target(Some(&self.target))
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

/// Off drops a target or a mode still waiting to be sent, which would no longer apply.
fn turn(on: bool) -> Request {
    if on {
        Request::flip(TOGGLE, true, humidifier::turn_on())
    } else {
        Request::flip(TOGGLE, false, humidifier::turn_off()).superseding(&[TARGET, MODE])
    }
}

/// The target row: the target while the humidifier is on, else _Off_.
fn target(state: &State, position: Position, pending: &Pending) -> Target {
    match position {
        Position::On => {}
        Position::Off => return Target::Shows(position.text().to_owned()),
        Position::Unknown => return Target::Shows(EMDASH.to_owned()),
    }
    let steps = Steps::shown(
        pending,
        state.target,
        Step {
            size: state.step,
            decimals: TARGET_DECIMALS,
        },
        state.bounds,
        |value| with_unit(format_number!(value, TARGET_DECIMALS), Some(PERCENT)),
    );
    steps.map_or_else(|| Target::Shows(EMDASH.to_owned()), Target::Steps)
}

/// The line under the name: what the device reports it is doing, whatever that is, else whether it is on;
/// then the current humidity, where the card does not show it large.
fn line(action: Option<Action>, position: Position, current: Option<&str>) -> String {
    let doing = action.map_or_else(|| position.text(), action_label);
    match current {
        Some(current) => fmt!("{doing} \u{b7} {current}"),
        None => doing.to_owned(),
    }
}

/// As Home Assistant's humidifier strings name each action.
fn action_label(action: Action) -> &'static str {
    match action {
        Action::Humidifying => "Humidifying",
        Action::Drying => "Drying",
        Action::Idle => "Idle",
        Action::Off => "Off",
    }
}

impl RowMode for Mode {
    fn name(&self) -> &str {
        Mode::name(self)
    }

    /// A humidifier turns off by its switch, never by a mode.
    fn turns_off(&self) -> bool {
        false
    }
}

/// The selected mode wears the tile's colour, as the frontend's modes do: blue while on, none otherwise.
fn look(mode: &Mode, position: Position) -> Look {
    Look {
        label: mode_label(mode),
        icon: mode_icon(mode),
        accent: (position == Position::On).then_some(ON_ACCENT),
    }
}

/// As Home Assistant's humidifier strings name each mode; one it does not define, by its own name.
fn mode_label(mode: &Mode) -> String {
    match mode {
        Mode::Normal => "Normal",
        Mode::Eco => "Eco",
        Mode::Away => "Away",
        Mode::Boost => "Boost",
        Mode::Comfort => "Comfort",
        Mode::Home => "Home",
        Mode::Sleep => "Sleep",
        Mode::Auto => "Auto",
        Mode::Baby => "Baby",
        Mode::Other(name) => name,
    }
    .to_owned()
}

/// The frontend's icon for a mode; a mode it has none for gets a dot, so a row of icons never falls back to labels.
fn mode_icon(mode: &Mode) -> Icon {
    Icon(match mode {
        Mode::Normal => &WATER_PERCENT,
        Mode::Eco => &LEAF,
        Mode::Away => &ACCOUNT_ARROW_RIGHT,
        Mode::Boost => &ROCKET_LAUNCH,
        Mode::Comfort => &SOFA,
        Mode::Home => &HOME,
        Mode::Sleep => &POWER_SLEEP,
        Mode::Auto => &REFRESH_AUTO,
        Mode::Baby => &BABY_CARRIAGE,
        Mode::Other(_) => &CIRCLE_MEDIUM,
    })
}

#[cfg(test)]
mod tests;
