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

//! A water heater's tile: its target and operation modes as far as each size has room, in each mode and state.

use bmc_gallery::prelude::*;
use home_assistant::{AttributeValue, Entity};
use home_assistant_tile::fixtures;
use home_assistant_tile::interaction::gesture::{Gesture, OnTap};
use home_assistant_tile::interaction::pending::Pending;
use home_assistant_tile::present::thermostat::water_heater::{State, Tile};
use home_assistant_tile::present::{Presenter, Reach, TemperatureUnit};
use home_assistant_tile::view::touches::Touches;

scene_meta! { title: "Widgets / Home Assistant Tile / Water heater" }

const MODES: [(&str, &str); 8] = [
    ("heat_pump", "Heat pump"),
    ("eco", "Eco"),
    ("performance", "Performance"),
    ("off", "Off"),
    ("vacation", "Vacation (not in HA)"),
    ("unknown", "Unknown"),
    ("unavailable", "Unavailable"),
    ("electric", "Electric"),
];
const OFFERED: [(&[&str], &str); 3] = [
    (&["eco", "heat_pump", "off", "performance"], "Four"),
    (
        &[
            "eco",
            "electric",
            "gas",
            "heat_pump",
            "high_demand",
            "off",
            "performance",
        ],
        "All seven",
    ),
    (
        &["eco", "heat_pump", "off", "vacation"],
        "With one HA does not define",
    ),
];
/// Its features' bits: all of them, all but turning on and off, or the modes alone.
const FEATURES: [(f64, &str); 3] = [(11.0, "All"), (3.0, "No on/off"), (2.0, "Modes only")];
const UNITS: [(Option<&str>, &str); 3] = [
    (Some("°C"), "Celsius"),
    (Some("°F"), "Fahrenheit"),
    (None, "On its way"),
];
const READINESS: [(Reach, &str); 2] = [
    (Reach::Ready, "Ready"),
    (Reach::Reconnecting, "Reconnecting"),
];

fn select<T: Copy>(ctx: &mut SceneCtx, name: &str, options: &[(T, &str)]) -> T {
    let labels: Vec<&str> = options.iter().map(|(_, label)| *label).collect();
    options[ctx.select(name, &labels, 0).get()].0
}

fn number(name: &str, value: f64) -> (&str, AttributeValue) {
    (name, AttributeValue::Number(value))
}

fn entity(mode: &str, offered: &[&str], features: f64, fahrenheit: bool) -> Entity {
    let (current, target, min, max) = if fahrenheit {
        (118.0, 125.0, 95.0, 140.0)
    } else {
        (48.0, 52.0, 35.0, 60.0)
    };
    Entity::reporting(
        mode,
        vec![
            number("current_temperature", current),
            number("temperature", target),
            number("min_temp", min),
            number("max_temp", max),
            number("supported_features", features),
            (
                "operation_list",
                AttributeValue::List(offered.iter().map(|mode| (*mode).to_owned()).collect()),
            ),
        ],
    )
}

#[scene(default)]
fn water_heater(ctx: &mut SceneCtx, ui: &mut Ui) {
    ctx.group("Water heater");
    let mode = select(ctx, "Mode", &MODES);
    let offered = select(ctx, "Modes offered", &OFFERED);
    let features = select(ctx, "Features", &FEATURES);
    let unit = select(ctx, "Unit", &UNITS);
    let reach = match mode {
        "unavailable" => Reach::Unavailable,
        _ => select(ctx, "Readiness", &READINESS),
    };
    let size_labels = fixtures::SIZES.map(|(_, label)| label);
    let size = fixtures::SIZES[ctx
        .select("Size", &size_labels, fixtures::DEFAULT_SIZE)
        .get()]
    .0;

    let unit = match unit {
        Some(unit) => TemperatureUnit::Known(Some(unit.to_owned())),
        None => TemperatureUnit::Awaiting,
    };
    let fahrenheit = unit == TemperatureUnit::Known(Some("°F".to_owned()));
    let state = State::read(&entity(mode, offered, features, fahrenheit), &unit);
    ctx.wrapping_flow(
        ui,
        [titled("Tile", size, move || {
            let pending = Pending::default();
            let gesture = Gesture::new(OnTap::Fires, None);
            let context = fixtures::context(&pending, &gesture, "Boiler", (None, reach), size);
            Tile::new(&state, &context).view(&Touches::default())
        })],
    );
}
