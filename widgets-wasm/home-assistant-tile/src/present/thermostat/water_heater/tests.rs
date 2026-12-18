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

use super::*;
use crate::fixtures::{self, SIZES};
use crate::interaction::gesture::{Gesture, OnTap};
use crate::interaction::pending::Timing;
use crate::present::Reach;
use crate::view::blocks::chips::Chips;
use crate::view::blocks::stepper::{Stepper, Touched, Track};
use bmc_wasm_sdk::wasm_test;
use home_assistant::{AttributeValue, CallId};

const MEDIUM: (u32, u32) = SIZES[1].0;
const FULL: (u32, u32) = SIZES[3].0;
/// A target temperature, operation modes, and turning on and off.
const ALL_FEATURES: f64 = 11.0;

fn number(name: &str, value: f64) -> (&str, AttributeValue) {
    (name, AttributeValue::Number(value))
}

fn offering(modes: &[&str]) -> (&'static str, AttributeValue) {
    (
        "operation_list",
        AttributeValue::List(modes.iter().map(|mode| (*mode).to_owned()).collect()),
    )
}

/// A water heater in `mode` at 48 °C, heating to 52 °C, with an extra attribute or two.
fn heater(mode: &str, extra: Vec<(&str, AttributeValue)>) -> Entity {
    let mut attributes = vec![
        number("current_temperature", 48.0),
        number("temperature", 52.0),
        number("min_temp", 40.0),
        number("max_temp", 65.0),
        number("supported_features", ALL_FEATURES),
        offering(&["eco", "heat_pump", "off", "performance"]),
    ];
    attributes.extend(extra);
    Entity::reporting(mode, attributes)
}

fn tile_with(entity: &Entity, pending: &Pending, size: (u32, u32)) -> Tile {
    Tile::new(
        &State::read(entity, Some(Unit::Celsius)),
        &fixtures::context(
            pending,
            &Gesture::new(OnTap::Fires, None),
            "Boiler",
            (None, Reach::Ready),
            size,
        ),
    )
}

fn tile_for(entity: &Entity) -> Tile {
    tile_with(entity, &Pending::default(), MEDIUM)
}

fn line(tile: &Tile) -> Line {
    tile.card
        .line
        .clone()
        .expect("BUG: a water heater's card always has a line")
}

fn target_of(tile: &Tile) -> Stepper {
    tile.rows
        .target(tile.target.as_ref())
        .expect("BUG: the tile shows its target")
}

fn chips(tile: &Tile) -> Option<Chips> {
    tile.rows.mode_chips(tile.modes.as_ref())
}

#[wasm_test]
fn the_line_tells_the_mode_alone() {
    assert_eq!(
        line(&tile_for(&heater("heat_pump", vec![]))),
        Line::State("Heat pump".to_owned())
    );
    assert_eq!(
        line(&tile_for(&heater("vacation", vec![]))),
        Line::State("vacation".to_owned()),
        "a mode Home Assistant does not define, by its own name"
    );
    assert_eq!(
        line(&tile_for(&Entity::reporting("unknown", vec![]))),
        Line::State("Unknown".to_owned())
    );
}

#[wasm_test]
fn only_a_water_heater_in_a_known_mode_other_than_off_keeps_the_disc() {
    let disc = |state: &str| tile_for(&heater(state, vec![])).card.disc;
    assert_eq!(disc("eco"), Disc::Tinted);
    assert_eq!(disc("off"), Disc::Bare);
    assert_eq!(disc("unknown"), Disc::Bare);
}

#[wasm_test]
fn off_on_its_way_changes_the_rows_but_not_the_heading() {
    let entity = heater("eco", vec![offering(&["eco", "off"])]);
    let mut pending = Pending::default();
    pending.submit(
        Request::choice(
            MODE,
            "off".to_owned(),
            water_heater::set_operation_mode(&OperationMode::Off),
            Timing::Now,
        ),
        |_, _| Ok(CallId::from_raw(1)),
    );
    let tile = tile_with(&entity, &pending, MEDIUM);
    assert_eq!(line(&tile), Line::State("Eco".to_owned()));
    assert_eq!(tile.card.color, Some(Accent::Green));
    assert_eq!(chips(&tile).and_then(|chips| chips.selected), Some(0));
}

#[wasm_test]
fn a_fullscreen_card_shows_the_current_temperature_large() {
    let tile = tile_with(&heater("eco", vec![]), &Pending::default(), FULL);
    assert_eq!(tile.reading, Reading::Words(unbroken("48 °C")));
}

#[wasm_test]
fn the_tile_wears_the_colour_of_its_mode_and_none_while_off() {
    let color = |mode| tile_for(&heater(mode, vec![])).card.color;
    assert_eq!(color("eco"), Some(Accent::Green));
    assert_eq!(color("heat_pump"), Some(Accent::Orange));
    assert_eq!(color("high_demand"), Some(Accent::DeepOrange));
    assert_eq!(color("vacation"), Some(Accent::Amber));
    assert_eq!(color("off"), None);
}

#[wasm_test]
fn the_card_turns_a_running_heater_off_and_one_that_is_off_on() {
    let service = |mode| match tile_for(&heater(mode, vec![])).card_action() {
        CardAction::Ready(request) => request.call().service,
        other => {
            panic!("BUG: a water heater that turns on and off has a card action, got {other:?}")
        }
    };
    assert_eq!(service("eco"), "turn_off");
    assert_eq!(service("off"), "turn_on");
    assert_eq!(
        service("unknown"),
        "turn_on",
        "as a switch in no known position"
    );
    let modes_only = heater("eco", vec![number("supported_features", 3.0)]);
    assert_eq!(tile_for(&modes_only).card_action(), CardAction::None);
}

#[wasm_test]
fn a_step_moves_the_target_within_the_bounds_once_the_taps_stop() {
    let tile = tile_for(&heater("eco", vec![]));
    let stepper = target_of(&tile);
    assert_eq!(stepper.track, Track::Value("52,0 °C".to_owned()));
    assert_eq!(
        tile.asked(&stepper.tap(Touched::Up)),
        Some(Request::number(
            TARGET,
            52.5,
            water_heater::set_temperature(52.5, 1),
            Timing::AfterTaps
        ))
    );
    let at_max = tile_for(&heater("eco", vec![number("temperature", 65.0)]));
    assert!(!target_of(&at_max).up, "nothing above the maximum");
}

#[wasm_test]
fn a_target_asked_for_shows_faint_until_home_assistant_confirms_it() {
    let eco = heater("eco", vec![]);
    let tile = tile_for(&eco);
    let request = tile
        .asked(&target_of(&tile).tap(Touched::Up))
        .expect("BUG: room to step up");
    let mut pending = Pending::default();
    pending.submit(request, |_, _| Ok(CallId::from_raw(1)));
    let asked = target_of(&tile_with(&eco, &pending, MEDIUM));
    assert_eq!(asked.track, Track::Value("52,5 °C".to_owned()));
    assert!(asked.pending);
}

#[wasm_test]
fn nothing_shows_in_degrees_or_steps_before_the_unit_is_known() {
    let tile = Tile::new(
        &State::read(&heater("eco", vec![]), None),
        &fixtures::context(
            &Pending::default(),
            &Gesture::new(OnTap::Fires, None),
            "Boiler",
            (None, Reach::Ready),
            FULL,
        ),
    );
    let stepper = target_of(&tile);
    assert_eq!(stepper.track, Track::Value(EMDASH.to_owned()));
    assert_eq!(tile.asked(&stepper.tap(Touched::Up)), None);
    assert_eq!(tile.reading, Reading::none());
}

#[wasm_test]
fn a_heater_that_is_off_shows_off_in_place_of_the_target_and_does_not_step() {
    let stepper = target_of(&tile_for(&heater("off", vec![])));
    assert_eq!(stepper.track, Track::Value("Off".to_owned()));
    assert!(!stepper.up && !stepper.down);
}

#[wasm_test]
fn turning_it_off_drops_a_target_still_waiting_to_be_sent() {
    let eco = heater("eco", vec![]);
    let tile = tile_for(&eco);
    let mut pending = Pending::default();
    pending.submit(
        tile.asked(&target_of(&tile).tap(Touched::Up))
            .expect("BUG: room to step up"),
        |_, _| Ok(CallId::from_raw(1)),
    );
    let CardAction::Ready(off) = tile_with(&eco, &pending, MEDIUM).card_action() else {
        panic!("BUG: a water heater that turns on and off has a card action");
    };
    pending.submit(off, |_, _| Ok(CallId::from_raw(2)));
    assert_eq!(pending.number(TARGET), None, "it no longer applies");
}

#[wasm_test]
fn a_heater_without_operation_modes_has_no_mode_row() {
    let plain = heater("eco", vec![number("supported_features", 9.0)]);
    assert_eq!(tile_for(&plain).modes, None);
}

#[wasm_test]
fn a_heater_without_a_target_has_no_target_row() {
    let modes_only = heater("eco", vec![number("supported_features", 2.0)]);
    assert_eq!(tile_for(&modes_only).target, None);
}

#[wasm_test]
fn off_drops_a_target_still_waiting_once_it_goes() {
    let tile = tile_for(&heater("eco", vec![offering(&["eco", "off"])]));
    let chips = chips(&tile).expect("BUG: two modes fit as chips");
    assert_eq!(
        tile.asked(&chips.tap(0)),
        Some(
            Request::choice(
                MODE,
                "off".to_owned(),
                water_heater::set_operation_mode(&OperationMode::Off),
                Timing::Now
            )
            .superseding_once_sent(&[TARGET])
        )
    );
}

#[wasm_test]
fn the_modes_come_in_the_frontends_order_with_one_it_does_not_define_last() {
    let tile = tile_for(&heater(
        "eco",
        vec![offering(&["vacation", "eco", "off", "heat_pump"])],
    ));
    let chips = chips(&tile).expect("BUG: four modes fit as chips");
    let labels: Vec<&str> = chips.chips.iter().map(|chip| chip.label.as_str()).collect();
    assert_eq!(labels, ["Off", "Eco", "Heat pump", "vacation"]);
    assert_eq!(chips.selected, Some(1));
    assert_eq!(chips.chips[3].icon, Some(Icon(&CIRCLE_MEDIUM)));
    assert_eq!(
        tile.asked(&chips.tap(2)),
        Some(Request::choice(
            MODE,
            "heat_pump".to_owned(),
            water_heater::set_operation_mode(&OperationMode::HeatPump),
            Timing::Now
        ))
    );
}
