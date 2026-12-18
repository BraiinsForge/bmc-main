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

//! Thermostats: the card turns one off and on again; its rows step the target and pick the mode,
//! as far as the card has room, and a fullscreen card shows the current temperature large.

use bmc_wasm_sdk::typography::{EMDASH, unbroken};
use bmc_wasm_sdk::*;
use home_assistant::Entity;
use home_assistant::domain::Bounds;
use home_assistant::domain::climate::{self, Features, HvacAction, HvacMode, TargetRange};
use home_assistant::domain::temperature::{self, Unit};

use super::modes::{Look, Modes, Offered, RowMode};
use super::target::{self, Direction, Steps, inward, rounded, stepped};
use super::temperatures::Temperatures;
use super::{MODE, Row, Rows, TARGET, TOGGLE};
use crate::interaction::pending::{Pending, RangeEnds, Request, Timing};
use crate::present::{CardAction, Context, Outcome, Presenter, card, card_action};
use crate::view::blocks::badge::{Disc, Mark};
use crate::view::blocks::range_stepper::{self, End, Layout, RangeStepper, Side};
use crate::view::card::{Card, Line, Reading, StateDisplay};
use crate::view::icons::{FIRE, POWER, SNOWFLAKE, WATER_PERCENT};
use crate::view::style::{Accent, Icon};
use crate::view::touches::Touches;

/// The colours of heat and cool, which a range's low and high ends wear too.
const HEAT_ACCENT: Accent = Accent::DeepOrange;
const COOL_ACCENT: Accent = Accent::Blue;
/// The frontend's tile lists the modes in this order, off first.
const MODE_ORDER: [HvacMode; 7] = [
    HvacMode::Off,
    HvacMode::FanOnly,
    HvacMode::Dry,
    HvacMode::Cool,
    HvacMode::Heat,
    HvacMode::HeatCool,
    HvacMode::Auto,
];

const THERMOSTAT: Svg = include_svg!("assets/mdi/thermostat.svg");
/// The frontend's icon for a climate entity, whatever its state.
pub(super) const ICON: Icon = Icon(&THERMOSTAT);
const SUN_SNOWFLAKE: Svg = include_svg!("assets/mdi/sun-snowflake-variant.svg");
const THERMOSTAT_AUTO: Svg = include_svg!("assets/mdi/thermostat-auto.svg");
const FAN: Svg = include_svg!("assets/mdi/fan.svg");

/// What the tile reads of a thermostat.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// None in `unknown`, or in a mode Home Assistant does not define.
    pub mode: Option<HvacMode>,
    pub modes: Vec<HvacMode>,
    pub action: Option<HvacAction>,
    pub current: Option<f64>,
    pub target: Option<f64>,
    pub range: Option<TargetRange>,
    pub bounds: Bounds,
    pub features: Features,
    /// None while the unit is on its way: no temperature shows, and nothing steps.
    pub temperatures: Option<Temperatures>,
}

impl State {
    #[must_use]
    pub fn read(entity: &Entity, unit: Option<Unit>) -> Self {
        Self {
            mode: climate::hvac_mode(entity),
            modes: climate::hvac_modes(entity),
            action: climate::hvac_action(entity),
            current: temperature::current_temperature(entity),
            target: temperature::target_temperature(entity),
            range: climate::target_range(entity),
            bounds: temperature::bounds(entity),
            features: Features::of(entity),
            temperatures: Temperatures::of(entity, unit),
        }
    }
}

/// The target row: a range to step either end of, else what the other kinds' target row holds.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    One(target::Target),
    Range {
        range: TargetRange,
        /// The end − and + move.
        selected: End,
        temperatures: Temperatures,
        bounds: Bounds,
        /// Drawn faint: ends from a run of − and + until Home Assistant confirms them.
        faint: bool,
    },
}

/// One frame of a thermostat's tile.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    card: Card,
    card_action: CardAction,
    reading: Reading,
    rows: Rows,
    /// How a range's ends share the target row.
    range_layout: Layout,
    target: Option<Target>,
    modes: Option<Modes<HvacMode>>,
}

impl Tile {
    /// `state`, with what the user asked for laid over its rows.
    #[must_use]
    pub fn new(state: &State, context: &Context) -> Self {
        let pending = context.pending;
        // The rows show a mode asked for at once; the heading tells the one Home Assistant reports.
        let mode = pending.choice(MODE).and_then(HvacMode::of).or(state.mode);
        // Not from `hvac_action`: a device that starts or stops cooling would move the end − and + step.
        let selected_range_end = context.selected_range_end.unwrap_or(End::Low);
        let target = target(state, mode, selected_range_end, pending);
        let offered = MODE_ORDER
            .into_iter()
            .filter(|known| state.modes.contains(known))
            .map(|known| Offered {
                mode: known,
                look: look(known),
            })
            .collect();
        let modes = Modes::new(offered, mode.as_ref(), pending.asked_by_taps(MODE));

        let room = context.room;
        let rows = Rows::new(context, target.is_some(), modes.is_some());

        let full = room.size == SizeVariant::Full;
        let current = state
            .current
            .zip(state.temperatures.as_ref())
            .map(|(current, temperatures)| temperatures.current(current));
        let toggles = state.features.turns_on() && state.features.turns_off();
        // Like a light's, a thermostat's tile set to neither tap nor hold is a status on purpose.
        let card_action = if toggles && context.gesture.can_fire() {
            card_action(
                context,
                !pending.asked(TOGGLE),
                Request::no_value(TOGGLE, climate::toggle()).superseding(&[TARGET, MODE]),
            )
        } else {
            CardAction::None
        };
        let display = StateDisplay {
            line: Some(Line::State(line(
                state.action,
                state.mode,
                current.as_deref().filter(|_| !full),
            ))),
            color: state.mode.and_then(mode_accent),
            icon: ICON,
            disc: match state.mode {
                Some(HvacMode::Off) | None => Disc::Bare,
                Some(_) => Disc::Tinted,
            },
            mark: state.mode.is_none().then_some(Mark::Unknown),
        };
        Self {
            card: card(context, display, &card_action),
            card_action,
            reading: current
                .map_or_else(Reading::none, |current| Reading::Words(unbroken(current))),
            rows,
            range_layout: match room.size {
                SizeVariant::Medium => Layout::Expanded,
                SizeVariant::Small | SizeVariant::Large | SizeVariant::Full => Layout::Even,
            },
            target,
            modes,
        }
    }

    /// The target row where it holds no range.
    fn one(&self) -> Option<&target::Target> {
        match self.target.as_ref()? {
            Target::One(one) => Some(one),
            Target::Range { .. } => None,
        }
    }

    fn range(&self) -> Option<RangeStepper> {
        let Some(Target::Range {
            range,
            selected,
            temperatures,
            bounds,
            faint,
        }) = self
            .target
            .as_ref()
            .filter(|_| self.rows.shows(Row::Target))
        else {
            return None;
        };
        let decimals = temperatures.decimals();
        let side = |value: f64, mode: HvacMode, accent: Accent| Side {
            icon: mode_icon(mode),
            color: accent.color(),
            value: unbroken(temperatures.text(value, decimals)),
            number: format_number!(value, decimals),
        };
        let value = end_value(*range, *selected);
        let limits = end_bounds(*range, *bounds, *selected, decimals);
        Some(RangeStepper {
            key: TARGET.name().to_owned(),
            low: side(range.low, HvacMode::Heat, HEAT_ACCENT),
            high: side(range.high, HvacMode::Cool, COOL_ACCENT),
            selected: *selected,
            layout: self.range_layout,
            down: self.rows.can_act && limits.min.is_none_or(|min| value > min),
            up: self.rows.can_act && limits.max.is_none_or(|max| value < max),
            selects: self.rows.can_act,
            pending: *faint,
            width: self.rows.width,
        })
    }

    /// Both ends, the selected one moved a step in `direction`, sent once the taps stop.
    fn range_after(&self, direction: Direction) -> Option<Request> {
        let Some(Target::Range {
            range,
            selected,
            temperatures,
            bounds,
            ..
        }) = &self.target
        else {
            return None;
        };
        let decimals = temperatures.decimals();
        let from = end_value(*range, *selected);
        let next = stepped(
            from,
            temperatures.step,
            direction,
            end_bounds(*range, *bounds, *selected, decimals),
        );
        if (next - from).abs() <= f64::EPSILON {
            return None;
        }
        let moved = match selected {
            End::Low => TargetRange {
                low: next,
                ..*range
            },
            End::High => TargetRange {
                high: next,
                ..*range
            },
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "temperatures, held to their places when read back"
        )]
        let ends = RangeEnds {
            low: moved.low as f32,
            high: moved.high as f32,
        };
        Some(Request::range(
            TARGET,
            ends,
            climate::set_temperature_range(moved, temperatures.range_decimals()),
            Timing::AfterTaps,
        ))
    }

    /// What a finger lifted from the target or the mode row asks of Home Assistant.
    fn asked(&self, touches: &Touches) -> Option<Request> {
        self.rows
            .target_asked(self.one(), touches, climate::set_temperature)
            .or_else(|| {
                self.rows.mode_asked(self.modes.as_ref(), touches, |mode| {
                    climate::set_hvac_mode(*mode)
                })
            })
    }
}

impl Presenter for Tile {
    fn view(&self, touches: &Touches) -> Node {
        let target = || {
            self.rows
                .target(self.one())
                .map(|stepper| stepper.view(touches))
                .or_else(|| self.range().map(|range| range.view(touches)))
        };
        let rows = self.rows.view(target, self.modes.as_ref(), touches);
        self.card.reading_over_rows(&self.reading, rows, touches)
    }

    fn touched(&self, touches: &Touches) -> Option<Outcome> {
        let Some(touch) = self.range().and_then(|range| range.touched(touches)) else {
            return self.asked(touches).map(Outcome::Request);
        };
        match touch {
            range_stepper::Touched::Select(end) => Some(Outcome::Select(end)),
            range_stepper::Touched::Down => self.range_after(Direction::Down).map(Outcome::Request),
            range_stepper::Touched::Up => self.range_after(Direction::Up).map(Outcome::Request),
        }
    }

    fn card_action(&self) -> CardAction {
        self.card_action.clone()
    }
}

/// The target row, or none for a thermostat with no target to show.
/// One that is off shows _Off_, as the frontend's does, and − and + move the `selected_range_end`.
fn target(
    state: &State,
    mode: Option<HvacMode>,
    selected_range_end: End,
    pending: &Pending,
) -> Option<Target> {
    if !state.features.target() && !state.features.range() {
        return None;
    }
    let shows = |text: String| Some(Target::One(target::Target::Shows(text)));
    if mode == Some(HvacMode::Off) {
        return shows(mode_label(HvacMode::Off).to_owned());
    }
    let Some(temperatures) = &state.temperatures else {
        return shows(EMDASH.to_owned());
    };
    let decimals = temperatures.decimals();
    // The frontend steps the one target whenever the entity reports it, and a range only without one.
    if state.features.target()
        && let Some(steps) = Steps::shown(
            pending,
            state.target,
            temperatures.step,
            state.bounds,
            |value| temperatures.text(value, decimals),
        )
    {
        return Some(Target::One(target::Target::Steps(steps)));
    }
    let asked_range = pending.range(TARGET).map(|asked| TargetRange {
        low: rounded(f64::from(asked.low), temperatures.range_decimals()),
        high: rounded(f64::from(asked.high), temperatures.range_decimals()),
    });
    match asked_range.or(state.range) {
        Some(range) if state.features.range() => Some(Target::Range {
            range,
            selected: selected_range_end,
            temperatures: temperatures.clone(),
            bounds: state.bounds,
            faint: pending.asked_by_taps(TARGET),
        }),
        Some(TargetRange { low, high }) => shows(fmt!(
            "{}\u{2013}{}",
            format_number!(low, decimals),
            temperatures.text(high, decimals)
        )),
        None => shows(EMDASH.to_owned()),
    }
}

fn end_value(range: TargetRange, end: End) -> f64 {
    match end {
        End::Low => range.low,
        End::High => range.high,
    }
}

/// Where `end` can go: within the entity's bounds and never past the other end;
/// then [`inward`], as the other end need not sit on the step's places either.
fn end_bounds(range: TargetRange, bounds: Bounds, end: End, decimals: u32) -> Bounds {
    let limits = match end {
        End::Low => Bounds {
            max: Some(bounds.max.map_or(range.high, |max| max.min(range.high))),
            ..bounds
        },
        End::High => Bounds {
            min: Some(bounds.min.map_or(range.low, |min| min.max(range.low))),
            ..bounds
        },
    };
    inward(limits, decimals)
}

/// The line under the name: what the device reports it is doing, whatever that is, else its mode;
/// then the current temperature, where the card does not show it large.
fn line(action: Option<HvacAction>, mode: Option<HvacMode>, current: Option<&str>) -> String {
    let doing = match (action, mode) {
        (Some(action), _) => action_label(action),
        (None, Some(mode)) => mode_label(mode),
        (None, None) => "Unknown",
    };
    match current {
        Some(current) => fmt!("{doing} \u{b7} {current}"),
        None => doing.to_owned(),
    }
}

impl RowMode for HvacMode {
    fn name(&self) -> &str {
        HvacMode::name(*self)
    }

    fn turns_off(&self) -> bool {
        *self == HvacMode::Off
    }
}

fn look(mode: HvacMode) -> Look {
    Look {
        label: mode_label(mode).to_owned(),
        icon: mode_icon(mode),
        accent: mode_accent(mode),
    }
}

/// As Home Assistant's climate strings name each mode.
fn mode_label(mode: HvacMode) -> &'static str {
    match mode {
        HvacMode::Off => "Off",
        HvacMode::Heat => "Heat",
        HvacMode::Cool => "Cool",
        HvacMode::HeatCool => "Heat/Cool",
        HvacMode::Auto => "Auto",
        HvacMode::Dry => "Dry",
        HvacMode::FanOnly => "Fan only",
    }
}

fn action_label(action: HvacAction) -> &'static str {
    match action {
        HvacAction::Off => "Off",
        HvacAction::Preheating => "Preheating",
        HvacAction::Heating => "Heating",
        HvacAction::Defrosting => "Defrosting",
        HvacAction::Cooling => "Cooling",
        HvacAction::Drying => "Drying",
        HvacAction::Fan => "Fan",
        HvacAction::Idle => "Idle",
    }
}

/// The frontend's icon for a mode.
fn mode_icon(mode: HvacMode) -> Icon {
    Icon(match mode {
        HvacMode::Off => &POWER,
        HvacMode::Heat => &FIRE,
        HvacMode::Cool => &SNOWFLAKE,
        HvacMode::HeatCool => &SUN_SNOWFLAKE,
        HvacMode::Auto => &THERMOSTAT_AUTO,
        HvacMode::Dry => &WATER_PERCENT,
        HvacMode::FanOnly => &FAN,
    })
}

/// The frontend's colour for a mode; none for off, which is drawn inactive.
/// Heat/cool is amber by the frontend's fallback: its own colour's name is misspelt there.
fn mode_accent(mode: HvacMode) -> Option<Accent> {
    match mode {
        HvacMode::Off => None,
        HvacMode::Heat => Some(HEAT_ACCENT),
        HvacMode::Cool => Some(COOL_ACCENT),
        HvacMode::HeatCool => Some(Accent::Amber),
        HvacMode::Auto => Some(Accent::Green),
        HvacMode::Dry => Some(Accent::Orange),
        HvacMode::FanOnly => Some(Accent::Cyan),
    }
}

#[cfg(test)]
mod tests;
