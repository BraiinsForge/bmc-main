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

//! A cover's or a valve's tile: the card toggles it, its commands open, stop and close it,
//! and its stepper moves it to a position.

use bmc_gallery::prelude::*;
use home_assistant::domain::cover::{ATTRIBUTES, Position};
use home_assistant::{AttributeValue, CallId, Entity};
use home_assistant_tile::fixtures;
use home_assistant_tile::interaction::gesture::Gesture;
use home_assistant_tile::interaction::pending::{Pending, Timing};
use home_assistant_tile::present::cover::{Kind, State, Tile};
use home_assistant_tile::present::{Presenter, Reach};
use home_assistant_tile::view::card;
use home_assistant_tile::view::touches::Touches;

scene_meta! { title: "Widgets / Home Assistant Tile / Cover" }

const KINDS: [(Kind, &str); 2] = [(Kind::Cover, "Cover"), (Kind::Valve, "Valve")];
/// Home Assistant's device classes; one of the other kind's reads as none.
const DEVICE_CLASSES: [(Option<&str>, &str); 13] = [
    (Some("garage"), "Garage"),
    (None, "None"),
    (Some("blind"), "Blind"),
    (Some("curtain"), "Curtain"),
    (Some("awning"), "Awning"),
    (Some("door"), "Door"),
    (Some("gate"), "Gate"),
    (Some("shutter"), "Shutter"),
    (Some("shade"), "Shade"),
    (Some("window"), "Window"),
    (Some("damper"), "Damper"),
    (Some("water"), "Water"),
    (Some("gas"), "Gas"),
];
const STATES: [(&str, &str); 5] = [
    ("open", "Open"),
    ("closed", "Closed"),
    ("opening", "Opening"),
    ("closing", "Closing"),
    ("unknown", "Unknown"),
];
const POSITIONS: [(Option<f64>, &str); 4] = [
    (Some(42.0), "42%"),
    (Some(0.0), "0%"),
    (Some(100.0), "100%"),
    (None, "None"),
];
/// `supported_features`: open 1, close 2, a position 4, stop 8.
const FEATURES: [(f64, &str); 4] = [
    (15.0, "All"),
    (11.0, "Open, close, stop"),
    (3.0, "Open, close"),
    (4.0, "Position only"),
];
const READINESS: [(Reach, &str); 2] =
    [(Reach::Ready, "Ready"), (Reach::Unavailable, "Unavailable")];
const NAMES: [(&str, &str); 2] = [
    ("Garage", "Short"),
    ("Living room window blind by the sofa", "Long"),
];

fn select<T: Copy>(ctx: &mut SceneCtx, name: &str, options: &[(T, &str)]) -> T {
    let labels: Vec<&str> = options.iter().map(|(_, label)| *label).collect();
    options[ctx.select(name, &labels, 0).get()].0
}

fn select_size(ctx: &mut SceneCtx) -> (u32, u32) {
    let labels = fixtures::SIZES.map(|(_, label)| label);
    fixtures::SIZES[ctx.select("Size", &labels, fixtures::DEFAULT_SIZE).get()].0
}

#[scene(default)]
fn cover(ctx: &mut SceneCtx, ui: &mut Ui) {
    ctx.group("Cover");
    let kind = select(ctx, "Kind", &KINDS);
    let device_class = select(ctx, "Device class", &DEVICE_CLASSES);
    let status = select(ctx, "State", &STATES);
    let position = select(ctx, "Position", &POSITIONS);
    let features = select(ctx, "Features", &FEATURES);
    let assumed = ctx.toggle("Assumed state", false).get();
    let stepping = ctx.toggle("Position from taps on its way", false).get();
    let reach = select(ctx, "Readiness", &READINESS);
    let (tap, hold_ms) = select(ctx, "Settings", &fixtures::SETTINGS);
    let name = select(ctx, "Name", &NAMES);
    let told = select(ctx, "Line", &fixtures::LINES).over(reach);
    let card_pressed = ctx.toggle("Card pressed", false).get();
    let size = select_size(ctx);

    let mut attributes = vec![
        ("supported_features", AttributeValue::Number(features)),
        ("assumed_state", AttributeValue::Bool(assumed)),
    ];
    if let Some(position) = position {
        attributes.push(("current_position", AttributeValue::Number(position)));
    }
    if let Some(device_class) = device_class {
        attributes.push((
            "device_class",
            AttributeValue::Text(device_class.to_owned()),
        ));
    }
    let state = State::read(kind, &Entity::tracked(status, attributes, ATTRIBUTES));
    let mut pending = Pending::default();
    if stepping {
        pending.submit(
            kind.move_to(Position::from_percent(70), Timing::AfterTaps),
            |_, _| Ok(CallId::from_raw(1)),
        );
    }
    let gesture = Gesture::new(tap, hold_ms);
    ctx.wrapping_flow(
        ui,
        [titled("Tile", size, move || {
            let tile = Tile::new(
                &state,
                &fixtures::context(&pending, &gesture, name, told, size),
            );
            let touches = if card_pressed {
                card::hold()
            } else {
                Touches::default()
            };
            tile.view(&touches)
        })],
    );
}
