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

//! Covers and valves: the card toggles one; where they support them, it shows open, stop and close,
//! and a position to move to, as far as the card has room.

use bmc_wasm_sdk::*;
use home_assistant::domain::cover::{self, Features, Position};
use home_assistant::domain::valve;
use home_assistant::{Entity, ServiceCall};

use super::level::{
    Shown, UNREPORTED, percent_of, percent_text, share_of, step_down, step_up, whole_percent,
};
use super::{CardAction, Context, Presenter, UNKNOWN_LINE, card, status_card_action};
use crate::interaction::pending::{Request, Slot, Timing};
use crate::view::blocks::badge::{Disc, Mark};
use crate::view::blocks::chips::{Chip, Chips, Role};
use crate::view::blocks::stepper::{Ends, Level, Stepper, Touched, Track};
use crate::view::card::{Card, Line, StateDisplay};
use crate::view::style::{Accent, Icon};
use crate::view::touches::Touches;

const CARD_ACTION: Slot = Slot::new("card_action");
const COMMAND: Slot = Slot::new("command");
const POSITION: Slot = Slot::new("position");
const COMMANDS: &str = "commands";

const ARROW_COLLAPSE_HORIZONTAL: Svg = include_svg!("assets/mdi/arrow-collapse-horizontal.svg");
const ARROW_COLLAPSE_UP: Svg = include_svg!("assets/mdi/arrow-collapse-up.svg");
const ARROW_DOWN: Svg = include_svg!("assets/mdi/arrow-down.svg");
const ARROW_DOWN_BOX: Svg = include_svg!("assets/mdi/arrow-down-box.svg");
const ARROW_EXPAND_DOWN: Svg = include_svg!("assets/mdi/arrow-expand-down.svg");
const ARROW_EXPAND_HORIZONTAL: Svg = include_svg!("assets/mdi/arrow-expand-horizontal.svg");
const ARROW_SPLIT_VERTICAL: Svg = include_svg!("assets/mdi/arrow-split-vertical.svg");
const ARROW_UP: Svg = include_svg!("assets/mdi/arrow-up.svg");
const ARROW_UP_BOX: Svg = include_svg!("assets/mdi/arrow-up-box.svg");
const AWNING: Svg = include_svg!("assets/mdi/awning.svg");
const AWNING_OUTLINE: Svg = include_svg!("assets/mdi/awning-outline.svg");
const BLINDS_HORIZONTAL: Svg = include_svg!("assets/mdi/blinds-horizontal.svg");
const BLINDS_HORIZONTAL_CLOSED: Svg = include_svg!("assets/mdi/blinds-horizontal-closed.svg");
const CARD: Svg = include_svg!("assets/mdi/card.svg");
const CIRCLE: Svg = include_svg!("assets/mdi/circle.svg");
const CIRCLE_SLICE_8: Svg = include_svg!("assets/mdi/circle-slice-8.svg");
const CURTAINS: Svg = include_svg!("assets/mdi/curtains.svg");
const CURTAINS_CLOSED: Svg = include_svg!("assets/mdi/curtains-closed.svg");
const DOCK_TOP: Svg = include_svg!("assets/mdi/dock-top.svg");
const DOOR_CLOSED: Svg = include_svg!("assets/mdi/door-closed.svg");
const DOOR_OPEN: Svg = include_svg!("assets/mdi/door-open.svg");
const GARAGE: Svg = include_svg!("assets/mdi/garage.svg");
const GARAGE_OPEN: Svg = include_svg!("assets/mdi/garage-open.svg");
const GATE: Svg = include_svg!("assets/mdi/gate.svg");
const GATE_OPEN: Svg = include_svg!("assets/mdi/gate-open.svg");
const METER_GAS: Svg = include_svg!("assets/mdi/meter-gas.svg");
const ROLLER_SHADE: Svg = include_svg!("assets/mdi/roller-shade.svg");
const ROLLER_SHADE_CLOSED: Svg = include_svg!("assets/mdi/roller-shade-closed.svg");
const STOP: Svg = include_svg!("assets/mdi/stop.svg");
const VALVE: Svg = include_svg!("assets/mdi/valve.svg");
const VALVE_CLOSED: Svg = include_svg!("assets/mdi/valve-closed.svg");
const VALVE_OPEN: Svg = include_svg!("assets/mdi/valve-open.svg");
const WINDOW_CLOSED_VARIANT: Svg = include_svg!("assets/mdi/window-closed-variant.svg");
const WINDOW_OPEN_VARIANT: Svg = include_svg!("assets/mdi/window-open-variant.svg");
const WINDOW_SHUTTER: Svg = include_svg!("assets/mdi/window-shutter.svg");
const WINDOW_SHUTTER_OPEN: Svg = include_svg!("assets/mdi/window-shutter-open.svg");

/// Covers and valves share their states, features and commands;
/// only their services, colour, icons and the order of their commands differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cover,
    Valve,
}

impl Kind {
    /// Its icon before its state is known: that of one without a device class, in no known state.
    pub(super) fn icon(self) -> Icon {
        let class = match self {
            Self::Cover => Class::Cover(None),
            Self::Valve => Class::Valve(None),
        };
        class.icon(None)
    }

    /// The frontend's colour while it is not closed.
    fn color(self) -> Accent {
        match self {
            Self::Cover => Accent::Purple,
            Self::Valve => Accent::Blue,
        }
    }

    /// The frontend's order: a valve's card feature puts close first.
    fn commands(self) -> [Command; 3] {
        match self {
            Self::Cover => [Command::Open, Command::Stop, Command::Close],
            Self::Valve => [Command::Close, Command::Stop, Command::Open],
        }
    }

    fn call(self, command: Command) -> ServiceCall {
        match (self, command) {
            (Self::Cover, Command::Open) => cover::open_cover(),
            (Self::Cover, Command::Stop) => cover::stop_cover(),
            (Self::Cover, Command::Close) => cover::close_cover(),
            (Self::Valve, Command::Open) => valve::open_valve(),
            (Self::Valve, Command::Stop) => valve::stop_valve(),
            (Self::Valve, Command::Close) => valve::close_valve(),
        }
    }

    /// Drops any position asked for, as one still waiting would start the cover again after the toggle stops it.
    #[must_use]
    fn toggle(self) -> Request {
        let call = match self {
            Self::Cover => cover::toggle(),
            Self::Valve => valve::toggle(),
        };
        Request::no_value(CARD_ACTION, call).superseding(&[POSITION])
    }

    /// Drops any position asked for, as one still waiting would start the cover again after Stop halts it.
    #[must_use]
    fn command(self, command: Command) -> Request {
        Request::no_value(COMMAND, self.call(command)).superseding(&[POSITION])
    }

    #[must_use]
    pub fn move_to(self, position: Position, timing: Timing) -> Request {
        let call = match self {
            Self::Cover => cover::set_cover_position(position),
            Self::Valve => valve::set_valve_position(position),
        };
        Request::number(POSITION, f32::from(position.as_percent()), call, timing)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    Stop,
    Close,
}

impl Command {
    /// Its chip's label, which the icon stands in for.
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Stop => "Stop",
            Self::Close => "Close",
        }
    }
}

/// What it covers or lets through, as its device class names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Cover(Option<cover::DeviceClass>),
    Valve(Option<valve::DeviceClass>),
}

impl Class {
    fn kind(self) -> Kind {
        match self {
            Self::Cover(_) => Kind::Cover,
            Self::Valve(_) => Kind::Valve,
        }
    }

    /// Home Assistant's icon for it in `status`; its default, for open, while the state is unknown.
    fn icon(self, status: Option<cover::State>) -> Icon {
        let icons = self.icons();
        Icon(match status {
            Some(cover::State::Open) | None => icons.open,
            Some(cover::State::Closed) => icons.closed,
            Some(cover::State::Opening) => icons.opening,
            Some(cover::State::Closing) => icons.closing,
        })
    }

    /// Home Assistant's `icons.json` for each device class; a state it gives no icon wears the default.
    fn icons(self) -> StateIcons {
        use cover::DeviceClass as Cover;
        match self {
            Self::Cover(None) => StateIcons {
                open: &DOCK_TOP,
                closed: &CARD,
                opening: &ARROW_UP_BOX,
                closing: &ARROW_DOWN_BOX,
            },
            Self::Cover(Some(Cover::Awning)) => StateIcons {
                open: &AWNING,
                closed: &AWNING_OUTLINE,
                opening: &ARROW_EXPAND_DOWN,
                closing: &ARROW_COLLAPSE_UP,
            },
            Self::Cover(Some(Cover::Blind)) => StateIcons {
                open: &BLINDS_HORIZONTAL,
                closed: &BLINDS_HORIZONTAL_CLOSED,
                opening: &ARROW_UP_BOX,
                closing: &ARROW_DOWN_BOX,
            },
            Self::Cover(Some(Cover::Curtain)) => StateIcons {
                open: &CURTAINS,
                closed: &CURTAINS_CLOSED,
                opening: &ARROW_SPLIT_VERTICAL,
                closing: &ARROW_COLLAPSE_HORIZONTAL,
            },
            Self::Cover(Some(Cover::Damper)) => StateIcons {
                open: &CIRCLE,
                closed: &CIRCLE_SLICE_8,
                opening: &CIRCLE,
                closing: &CIRCLE,
            },
            Self::Cover(Some(Cover::Door)) => StateIcons {
                open: &DOOR_OPEN,
                closed: &DOOR_CLOSED,
                opening: &DOOR_OPEN,
                closing: &DOOR_OPEN,
            },
            Self::Cover(Some(Cover::Garage)) => StateIcons {
                open: &GARAGE_OPEN,
                closed: &GARAGE,
                opening: &ARROW_UP_BOX,
                closing: &ARROW_DOWN_BOX,
            },
            Self::Cover(Some(Cover::Gate)) => StateIcons {
                open: &GATE_OPEN,
                closed: &GATE,
                opening: &ARROW_SPLIT_VERTICAL,
                closing: &ARROW_COLLAPSE_HORIZONTAL,
            },
            Self::Cover(Some(Cover::Shade)) => StateIcons {
                open: &ROLLER_SHADE,
                closed: &ROLLER_SHADE_CLOSED,
                opening: &ARROW_UP_BOX,
                closing: &ARROW_DOWN_BOX,
            },
            Self::Cover(Some(Cover::Shutter)) => StateIcons {
                open: &WINDOW_SHUTTER_OPEN,
                closed: &WINDOW_SHUTTER,
                opening: &ARROW_UP_BOX,
                closing: &ARROW_DOWN_BOX,
            },
            Self::Cover(Some(Cover::Window)) => StateIcons {
                open: &WINDOW_OPEN_VARIANT,
                closed: &WINDOW_CLOSED_VARIANT,
                opening: &ARROW_UP_BOX,
                closing: &ARROW_DOWN_BOX,
            },
            Self::Valve(None | Some(valve::DeviceClass::Water)) => StateIcons {
                open: &VALVE_OPEN,
                closed: &VALVE_CLOSED,
                opening: &VALVE,
                closing: &VALVE,
            },
            Self::Valve(Some(valve::DeviceClass::Gas)) => StateIcons {
                open: &METER_GAS,
                closed: &METER_GAS,
                opening: &METER_GAS,
                closing: &METER_GAS,
            },
        }
    }

    fn command_icon(self, command: Command) -> Icon {
        let icons = self.command_icons();
        Icon(match command {
            Command::Open => icons.open,
            Command::Stop => &STOP,
            Command::Close => icons.close,
        })
    }

    /// The frontend's `computeOpenIcon` and `computeCloseIcon`: an awning's arrows point the way its cloth moves.
    fn command_icons(self) -> CommandIcons {
        use cover::DeviceClass as Cover;
        match self {
            Self::Valve(_) => CommandIcons {
                open: &VALVE_OPEN,
                close: &VALVE_CLOSED,
            },
            Self::Cover(Some(Cover::Door)) => CommandIcons {
                open: &DOOR_OPEN,
                close: &DOOR_CLOSED,
            },
            Self::Cover(Some(Cover::Gate)) => CommandIcons {
                open: &GATE_OPEN,
                close: &GATE,
            },
            Self::Cover(Some(Cover::Curtain)) => CommandIcons {
                open: &ARROW_EXPAND_HORIZONTAL,
                close: &ARROW_COLLAPSE_HORIZONTAL,
            },
            Self::Cover(Some(Cover::Awning)) => CommandIcons {
                open: &ARROW_DOWN,
                close: &ARROW_UP,
            },
            Self::Cover(
                Some(
                    Cover::Blind
                    | Cover::Damper
                    | Cover::Garage
                    | Cover::Shade
                    | Cover::Shutter
                    | Cover::Window,
                )
                | None,
            ) => CommandIcons {
                open: &ARROW_UP,
                close: &ARROW_DOWN,
            },
        }
    }
}

/// The icon a cover or a valve wears in each of its states.
#[derive(Debug, Clone, Copy)]
struct StateIcons {
    open: &'static Svg,
    closed: &'static Svg,
    opening: &'static Svg,
    closing: &'static Svg,
}

/// The icons on its Open and Close buttons.
#[derive(Debug, Clone, Copy)]
struct CommandIcons {
    open: &'static Svg,
    close: &'static Svg,
}

/// What the tile reads of a cover or a valve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    /// None while Home Assistant knows no state for it.
    pub status: Option<cover::State>,
    pub position: Option<Position>,
    pub features: Features,
    pub class: Class,
    /// The frontend's `canOpen`: whether Open has something to do now.
    pub can_open: bool,
    /// The frontend's `canStop`.
    pub can_stop: bool,
    /// The frontend's `canClose`.
    pub can_close: bool,
}

impl State {
    #[must_use]
    pub fn read(kind: Kind, entity: &Entity) -> Self {
        match kind {
            Kind::Cover => Self {
                status: cover::state(entity),
                position: cover::position(entity),
                features: cover::features(entity),
                class: Class::Cover(cover::device_class(entity)),
                can_open: cover::can_open(entity),
                can_stop: cover::can_stop(entity),
                can_close: cover::can_close(entity),
            },
            Kind::Valve => Self {
                status: valve::state(entity),
                position: valve::position(entity),
                features: valve::features(entity),
                class: Class::Valve(valve::device_class(entity)),
                can_open: valve::can_open(entity),
                can_stop: valve::can_stop(entity),
                can_close: valve::can_close(entity),
            },
        }
    }

    fn supports(&self, command: Command) -> bool {
        match command {
            Command::Open => self.features.open,
            Command::Stop => self.features.stop,
            Command::Close => self.features.close,
        }
    }

    fn can(&self, command: Command) -> bool {
        match command {
            Command::Open => self.can_open,
            Command::Stop => self.can_stop,
            Command::Close => self.can_close,
        }
    }
}

/// A supported command, and whether it has something to do now: the frontend's `canOpen`, `canStop` and `canClose`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Offer {
    command: Command,
    can_now: bool,
}

/// A row of blocks under the heading, in the order a card with less room drops them from the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Commands,
    Position,
}

/// One frame of a cover's or a valve's tile.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    class: Class,
    card: Card,
    card_action: CardAction,
    rows: Vec<Row>,
    width: f32,
    can_act: bool,
    /// The supported ones, in the frontend's order.
    commands: Vec<Offer>,
    /// Only for one that moves to a position.
    position: Option<Shown<Position>>,
}

impl Tile {
    /// `state` with a position the user asked for laid over it.
    #[must_use]
    pub fn new(state: &State, context: &Context) -> Self {
        let kind = state.class.kind();
        let pending = context.pending;
        let commands: Vec<Offer> = kind
            .commands()
            .into_iter()
            .filter(|command| state.supports(*command))
            .map(|command| Offer {
                command,
                can_now: state.can(command),
            })
            .collect();
        let position = state.features.set_position.then(|| {
            Shown::over(
                state.position,
                pending
                    .number(POSITION)
                    .map(|number| Position::from_percent(whole_percent(number))),
                pending.asked_by_taps(POSITION),
            )
        });

        let (rows, width) = context.room.fit([
            (Row::Commands, !commands.is_empty()),
            (Row::Position, position.is_some()),
        ]);

        let active = matches!(
            state.status,
            Some(cover::State::Open | cover::State::Opening | cover::State::Closing)
        );
        let toggles = state.features.open && state.features.close;
        let card_action = if toggles {
            status_card_action(context, !pending.asked(CARD_ACTION), kind.toggle())
        } else {
            CardAction::None
        };
        let display = StateDisplay {
            line: Some(Line::State(line(
                state.status,
                state.position.filter(|_| !rows.contains(&Row::Position)),
            ))),
            color: active.then_some(kind.color()),
            icon: state.class.icon(state.status),
            disc: if active { Disc::Tinted } else { Disc::Bare },
            mark: state.status.is_none().then_some(Mark::Unknown),
        };
        Self {
            class: state.class,
            card: card(context, display, &card_action),
            card_action,
            rows,
            width,
            can_act: context.can_act(),
            commands,
            position,
        }
    }

    fn shows(&self, row: Row) -> bool {
        self.rows.contains(&row)
    }

    fn commands(&self) -> Option<Chips> {
        if !self.shows(Row::Commands) {
            return None;
        }
        Some(Chips {
            key: COMMANDS.to_owned(),
            chips: self
                .commands
                .iter()
                .map(|offer| Chip {
                    label: offer.command.label().to_owned(),
                    icon: Some(self.class.command_icon(offer.command)),
                    accent: None,
                    enabled: self.can_act && offer.can_now,
                })
                .collect(),
            selected: None,
            role: Role::Commands,
            width: self.width,
        })
    }

    fn position(&self) -> Option<Stepper> {
        let shown = self.position.filter(|_| self.shows(Row::Position))?;
        let position = shown.value;
        Some(Stepper {
            key: POSITION.name().to_owned(),
            ends: Ends::Signs,
            down: self.can_act && position.is_some_and(|position| !position.is_closed()),
            up: self.can_act && position.is_some_and(|position| !position.is_fully_open()),
            pending: shown.faint,
            track: Track::Level {
                value: position.map_or_else(|| UNREPORTED.to_owned(), position_text),
                level: Level {
                    share: position.map_or(0.0, |position| share_of(position.as_percent())),
                    color: self.class.kind().color().color(),
                },
            },
            width: self.width,
        })
    }

    /// − and + land on the next step once the taps stop; a tap on the bar moves there at once.
    fn position_after(&self, touched: Touched) -> Option<Request> {
        let current = self.position?.value?;
        let step = |next: fn(u8) -> u8| Position::from_percent(next(current.as_percent()));
        let (position, timing) = match touched {
            Touched::Set(share) => (Position::from_percent(percent_of(share)), Timing::Now),
            Touched::Up => (step(step_up), Timing::AfterTaps),
            Touched::Down => (step(step_down), Timing::AfterTaps),
        };
        Some(self.class.kind().move_to(position, timing))
    }
}

impl Presenter for Tile {
    fn view(&self, touches: &Touches) -> Node {
        let rows = self
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Commands => self.commands().map(|chips| chips.view(touches)),
                Row::Position => self.position().map(|stepper| stepper.view(touches)),
            })
            .collect();
        self.card.with_rows(rows, touches)
    }

    fn touched(&self, touches: &Touches) -> Option<Request> {
        if let Some(chip) = self.commands().and_then(|chips| chips.touched(touches)) {
            return Some(self.class.kind().command(self.commands[chip].command));
        }
        let touch = self.position()?.touched(touches)?;
        self.position_after(touch)
    }

    fn card_action(&self) -> CardAction {
        self.card_action.clone()
    }
}

/// The line under the name: as the frontend's tile tells one, its position unless that is 0,
/// and unless its bar already shows it.
fn line(status: Option<cover::State>, position: Option<Position>) -> String {
    let status = match status {
        Some(cover::State::Open) => "Open",
        Some(cover::State::Closed) => "Closed",
        Some(cover::State::Opening) => "Opening",
        Some(cover::State::Closing) => "Closing",
        None => UNKNOWN_LINE,
    };
    match position.filter(|position| !position.is_closed()) {
        Some(position) => fmt!("{status} · {}", position_text(position)),
        None => status.to_owned(),
    }
}

fn position_text(position: Position) -> String {
    percent_text(position.as_percent())
}

#[cfg(test)]
mod tests;
