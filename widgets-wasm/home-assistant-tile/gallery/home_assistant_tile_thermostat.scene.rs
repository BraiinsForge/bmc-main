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

//! A thermostat's tile: its target and modes as far as each size has room, in each mode and state.

use bmc_gallery::prelude::*;
use home_assistant::domain::temperature::Unit;
use home_assistant::{AttributeValue, Entity};
use home_assistant_tile::fixtures;
use home_assistant_tile::interaction::gesture::{Gesture, OnTap};
use home_assistant_tile::interaction::pending::Pending;
use home_assistant_tile::present::thermostat::climate::{State, Tile};
use home_assistant_tile::present::{Context, Presenter, Reach};
use home_assistant_tile::view::blocks::range_stepper::End;
use home_assistant_tile::view::touches::Touches;

scene_meta! { title: "Widgets / Home Assistant Tile / Thermostat" }

const MODES: [(&str, &str); 9] = [
    ("heat", "Heat"),
    ("off", "Off"),
    ("cool", "Cool"),
    ("heat_cool", "Heat/Cool"),
    ("auto", "Auto"),
    ("unknown", "Unknown"),
    ("unavailable", "Unavailable"),
    ("dry", "Dry"),
    ("fan_only", "Fan only"),
];
const ACTIONS: [(Option<&str>, &str); 6] = [
    (Some("heating"), "Heating"),
    (Some("idle"), "Idle"),
    (Some("cooling"), "Cooling"),
    (None, "None"),
    (Some("drying"), "Drying"),
    (Some("fan"), "Fan"),
];
const OFFERED: [(&[&str], &str); 3] = [
    (&["heat", "off"], "Heat and off"),
    (&["off", "heat", "cool", "heat_cool"], "Four"),
    (
        &[
            "off",
            "fan_only",
            "dry",
            "cool",
            "heat",
            "heat_cool",
            "auto",
        ],
        "All seven",
    ),
];
const UNITS: [(Option<Unit>, &str); 3] = [
    (Some(Unit::Celsius), "Celsius"),
    (Some(Unit::Fahrenheit), "Fahrenheit"),
    (None, "On its way"),
];
const SELECTED_RANGE_ENDS: [(Option<End>, &str); 3] = [
    (None, "Default"),
    (Some(End::Low), "Low"),
    (Some(End::High), "High"),
];
/// A range's ends, and the highest target of a device that reports it where the scene's own would not reach.
#[derive(Clone, Copy)]
struct Range {
    low: f64,
    high: f64,
    max: Option<f64>,
}

const RANGES: [(Range, &str); 3] = [
    (
        Range {
            low: 21.0,
            high: 24.0,
            max: None,
        },
        "Apart",
    ),
    (
        Range {
            low: 24.0,
            high: 24.0,
            max: None,
        },
        "Ends meet",
    ),
    (
        Range {
            low: 100.25,
            high: 100.75,
            max: Some(104.0),
        },
        "Long",
    ),
];
/// The entity's own step, which sets how many places a value shows.
const STEPS: [(Option<f64>, &str); 2] = [(None, "Default"), (Some(0.25), "Quarter")];
const READINESS: [(Reach, &str); 2] = [
    (Reach::Ready, "Ready"),
    (Reach::Reconnecting, "Reconnecting"),
];
/// Target temperature, turn off and turn on.
const THERMOSTAT_FEATURES: f64 = 385.0;
/// A low and a high target only.
const RANGE_FEATURES: f64 = 2.0;

fn select<T: Copy>(ctx: &mut SceneCtx, name: &str, options: &[(T, &str)]) -> T {
    let labels: Vec<&str> = options.iter().map(|(_, label)| *label).collect();
    options[ctx.select(name, &labels, 0).get()].0
}

fn number(name: &str, value: f64) -> (&str, AttributeValue) {
    (name, AttributeValue::Number(value))
}

fn entity(
    mode: &str,
    action: Option<&str>,
    offered: &[&str],
    fahrenheit: bool,
    range: Range,
    step: Option<f64>,
) -> Entity {
    let (current, target, min, max) = if fahrenheit {
        (69.4, 71.0, 45.0, 95.0)
    } else {
        (20.8, 21.5, 7.0, 35.0)
    };
    let max = range.max.unwrap_or(max);
    let ranged = mode == "heat_cool";
    let mut attributes = vec![
        number("current_temperature", current),
        number("min_temp", min),
        number("max_temp", max),
        (
            "hvac_modes",
            AttributeValue::List(offered.iter().map(|mode| (*mode).to_owned()).collect()),
        ),
    ];
    if ranged {
        attributes.extend([
            number("target_temp_low", range.low),
            number("target_temp_high", range.high),
            number("supported_features", RANGE_FEATURES),
        ]);
    } else {
        attributes.extend([
            number("temperature", target),
            number("supported_features", THERMOSTAT_FEATURES),
        ]);
    }
    if let Some(action) = action {
        attributes.push(("hvac_action", AttributeValue::Text(action.to_owned())));
    }
    if let Some(step) = step {
        attributes.push(number("target_temp_step", step));
    }
    Entity::reporting(mode, attributes)
}

#[scene(default)]
fn thermostat(ctx: &mut SceneCtx, ui: &mut Ui) {
    ctx.group("Thermostat");
    let mode = select(ctx, "Mode", &MODES);
    let action = select(ctx, "Action", &ACTIONS);
    let offered = select(ctx, "Modes offered", &OFFERED);
    let unit = select(ctx, "Unit", &UNITS);
    let range = select(ctx, "Range", &RANGES);
    let selected_range_end = select(ctx, "Selected range end", &SELECTED_RANGE_ENDS);
    let step = select(ctx, "Step", &STEPS);
    let reach = match mode {
        "unavailable" => Reach::Unavailable,
        _ => select(ctx, "Readiness", &READINESS),
    };
    let size_labels = fixtures::SIZES.map(|(_, label)| label);
    let size = fixtures::SIZES[ctx
        .select("Size", &size_labels, fixtures::DEFAULT_SIZE)
        .get()]
    .0;

    let fahrenheit = unit == Some(Unit::Fahrenheit);
    let state = State::read(
        &entity(mode, action, offered, fahrenheit, range, step),
        unit,
    );
    ctx.wrapping_flow(
        ui,
        [titled("Tile", size, move || {
            let pending = Pending::default();
            let gesture = Gesture::new(OnTap::Fires, None);
            let context = Context {
                selected_range_end,
                ..fixtures::context(&pending, &gesture, "Living room", (None, reach), size)
            };
            Tile::new(&state, &context).view(&Touches::default())
        })],
    );
}
