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

//! A humidifier's tile: its target humidity and modes as far as each size has room, on, off and in each state.

use bmc_gallery::prelude::*;
use home_assistant::{AttributeValue, Entity};
use home_assistant_tile::fixtures;
use home_assistant_tile::interaction::gesture::{Gesture, OnTap};
use home_assistant_tile::interaction::pending::Pending;
use home_assistant_tile::present::thermostat::humidifier::{State, Tile};
use home_assistant_tile::present::{Presenter, Reach};
use home_assistant_tile::view::touches::Touches;

scene_meta! { title: "Widgets / Home Assistant Tile / Humidifier" }

const STATES: [(&str, &str); 4] = [
    ("on", "On"),
    ("off", "Off"),
    ("unknown", "Unknown"),
    ("unavailable", "Unavailable"),
];
const ACTIONS: [(Option<&str>, &str); 4] = [
    (Some("humidifying"), "Humidifying"),
    (Some("drying"), "Drying"),
    (Some("idle"), "Idle"),
    (None, "None"),
];
const OFFERED: [(&[&str], &str); 4] = [
    (&["normal", "eco", "sleep"], "Three"),
    (
        &[
            "normal", "eco", "away", "boost", "comfort", "home", "sleep", "auto", "baby",
        ],
        "All nine",
    ),
    (&["normal", "eco", "turbo"], "With one HA does not define"),
    (&[], "None"),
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

fn entity(state: &str, action: Option<&str>, offered: &[&str]) -> Entity {
    let mut attributes = vec![
        number("current_humidity", 41.0),
        number("humidity", 45.0),
        number("min_humidity", 30.0),
        number("max_humidity", 70.0),
        // Modes, where the entity offers any.
        number(
            "supported_features",
            if offered.is_empty() { 0.0 } else { 1.0 },
        ),
        (
            "available_modes",
            AttributeValue::List(offered.iter().map(|mode| (*mode).to_owned()).collect()),
        ),
    ];
    if let Some(mode) = offered.get(1) {
        attributes.push(("mode", AttributeValue::Text((*mode).to_owned())));
    }
    if let Some(action) = action {
        attributes.push(("action", AttributeValue::Text(action.to_owned())));
    }
    Entity::reporting(state, attributes)
}

#[scene(default)]
fn humidifier(ctx: &mut SceneCtx, ui: &mut Ui) {
    ctx.group("Humidifier");
    let state = select(ctx, "State", &STATES);
    let action = select(ctx, "Action", &ACTIONS);
    let offered = select(ctx, "Modes offered", &OFFERED);
    let reach = match state {
        "unavailable" => Reach::Unavailable,
        _ => select(ctx, "Readiness", &READINESS),
    };
    let size_labels = fixtures::SIZES.map(|(_, label)| label);
    let size = fixtures::SIZES[ctx
        .select("Size", &size_labels, fixtures::DEFAULT_SIZE)
        .get()]
    .0;

    let state = State::read(&entity(state, action, offered));
    ctx.wrapping_flow(
        ui,
        [titled("Tile", size, move || {
            let pending = Pending::default();
            let gesture = Gesture::new(OnTap::Fires, None);
            let context = fixtures::context(&pending, &gesture, "Bedroom", (None, reach), size);
            Tile::new(&state, &context).view(&Touches::default())
        })],
    );
}
