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
/// Modes.
const MODES_FEATURE: f64 = 1.0;

fn number(name: &str, value: f64) -> (&str, AttributeValue) {
    (name, AttributeValue::Number(value))
}

fn text(name: &'static str, value: &str) -> (&'static str, AttributeValue) {
    (name, AttributeValue::Text(value.to_owned()))
}

/// A humidifier in `state` at 41%, aiming for 45%, with an extra attribute or two.
fn humidifier(state: &str, extra: Vec<(&str, AttributeValue)>) -> Entity {
    let mut attributes = vec![
        number("current_humidity", 41.0),
        number("humidity", 45.0),
        number("min_humidity", 30.0),
        number("max_humidity", 70.0),
        number("supported_features", MODES_FEATURE),
        (
            "available_modes",
            AttributeValue::List(["normal", "eco", "sleep"].map(str::to_owned).to_vec()),
        ),
        text("mode", "eco"),
    ];
    attributes.extend(extra);
    Entity::reporting(state, attributes)
}

fn tile_with(entity: &Entity, pending: &Pending, size: (u32, u32)) -> Tile {
    Tile::new(
        &State::read(entity),
        &fixtures::context(
            pending,
            &Gesture::new(OnTap::Fires, None),
            "Bedroom",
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
        .expect("BUG: a humidifier's card always has a line")
}

fn target_of(tile: &Tile) -> Stepper {
    tile.rows
        .target(Some(&tile.target))
        .expect("BUG: the tile shows its target")
}

fn chips(tile: &Tile) -> Option<Chips> {
    tile.rows.mode_chips(tile.modes.as_ref())
}

fn picker(tile: &Tile) -> Option<Stepper> {
    tile.rows.mode_picker(tile.modes.as_ref())
}

#[wasm_test]
fn the_line_tells_what_the_device_is_doing_else_whether_it_is_on_and_the_humidity() {
    let humidifying = humidifier("on", vec![text("action", "humidifying")]);
    assert_eq!(
        line(&tile_for(&humidifying)),
        Line::State("Humidifying · 41%".to_owned())
    );
    assert_eq!(
        line(&tile_for(&humidifier("on", vec![]))),
        Line::State("On · 41%".to_owned())
    );
    assert_eq!(
        line(&tile_with(
            &humidifier("off", vec![]),
            &Pending::default(),
            FULL
        )),
        Line::State("Off".to_owned()),
        "a fullscreen card shows the humidity large instead"
    );
}

#[wasm_test]
fn a_flip_on_its_way_tells_the_position_asked_for_rather_than_what_the_device_did() {
    let mut pending = Pending::default();
    pending.submit(turn(false), |_, _| Ok(CallId::from_raw(1)));
    let tile = tile_with(
        &humidifier("on", vec![text("action", "humidifying")]),
        &pending,
        MEDIUM,
    );
    assert_eq!(line(&tile), Line::State("Off · 41%".to_owned()));
    assert_eq!(tile.card.color, None);
}

#[wasm_test]
fn a_fullscreen_card_shows_the_current_humidity_large() {
    let tile = tile_with(&humidifier("on", vec![]), &Pending::default(), FULL);
    assert_eq!(tile.reading, Reading::Words("41%".to_owned()));
}

#[wasm_test]
fn the_tile_is_blue_while_on_and_the_card_switches_it() {
    let service = |tile: &Tile| match tile.card_action() {
        CardAction::Ready(request) => request.call().service,
        other => panic!("BUG: a humidifier's card switches it, got {other:?}"),
    };
    let on = tile_for(&humidifier("on", vec![]));
    assert_eq!(on.card.color, Some(Accent::Blue));
    assert_eq!(service(&on), "turn_off");
    let off = tile_for(&humidifier("off", vec![]));
    assert_eq!(off.card.color, None);
    assert_eq!(service(&off), "turn_on");
    assert_eq!(
        service(&tile_for(&humidifier("unknown", vec![]))),
        "turn_on",
        "as a switch in no known position"
    );
}

#[wasm_test]
fn turning_it_off_drops_a_target_still_waiting_to_be_sent() {
    let on = humidifier("on", vec![]);
    let tile = tile_for(&on);
    let mut pending = Pending::default();
    pending.submit(
        tile.asked(&target_of(&tile).tap(Touched::Up))
            .expect("BUG: room to step up"),
        |_, _| Ok(CallId::from_raw(1)),
    );
    let CardAction::Ready(off) = tile_with(&on, &pending, MEDIUM).card_action() else {
        panic!("BUG: a humidifier's card switches it");
    };
    pending.submit(off, |_, _| Ok(CallId::from_raw(2)));
    assert_eq!(pending.number(TARGET), None, "it no longer applies");
}

#[wasm_test]
fn a_humidifier_in_no_known_state_says_so_and_has_no_target_to_step() {
    let tile = tile_for(&humidifier("unknown", vec![]));
    assert_eq!(line(&tile), Line::State("Unknown · 41%".to_owned()));
    assert_eq!(tile.card.mark, Some(Mark::Unknown));
    assert_eq!(
        tile.card.disc,
        Disc::Bare,
        "as a switch in no known position"
    );
    let stepper = target_of(&tile);
    assert_eq!(stepper.track, Track::Value(EMDASH.to_owned()));
    assert!(!stepper.up && !stepper.down);
}

#[wasm_test]
fn a_target_asked_for_shows_faint_until_home_assistant_confirms_it() {
    let on = humidifier("on", vec![]);
    let tile = tile_for(&on);
    let request = tile
        .asked(&target_of(&tile).tap(Touched::Up))
        .expect("BUG: room to step up");
    let mut pending = Pending::default();
    pending.submit(request, |_, _| Ok(CallId::from_raw(1)));
    let asked = target_of(&tile_with(&on, &pending, MEDIUM));
    assert_eq!(asked.track, Track::Value("46%".to_owned()));
    assert!(asked.pending);
}

#[wasm_test]
fn a_step_moves_the_target_by_a_whole_percent_within_the_bounds() {
    let tile = tile_for(&humidifier("on", vec![]));
    let stepper = target_of(&tile);
    assert_eq!(stepper.track, Track::Value("45%".to_owned()));
    assert_eq!(
        tile.asked(&stepper.tap(Touched::Up)),
        Some(Request::number(
            TARGET,
            46.0,
            humidifier::set_humidity(46.0),
            Timing::AfterTaps
        ))
    );
    let at_max = tile_for(&humidifier("on", vec![number("humidity", 70.0)]));
    assert!(!target_of(&at_max).up, "nothing above the maximum");
}

#[wasm_test]
fn a_humidifier_that_is_off_shows_off_in_place_of_the_target_and_does_not_step() {
    let stepper = target_of(&tile_for(&humidifier("off", vec![])));
    assert_eq!(stepper.track, Track::Value("Off".to_owned()));
    assert!(!stepper.up && !stepper.down);
}

#[wasm_test]
fn the_modes_come_as_the_entity_lists_them_and_a_chip_sets_one_at_once() {
    let tile = tile_for(&humidifier("on", vec![]));
    let chips = chips(&tile).expect("BUG: three modes fit as chips");
    let labels: Vec<&str> = chips.chips.iter().map(|chip| chip.label.as_str()).collect();
    assert_eq!(labels, ["Normal", "Eco", "Sleep"]);
    assert_eq!(chips.selected, Some(1));
    assert_eq!(
        tile.asked(&chips.tap(2)),
        Some(Request::choice(
            MODE,
            "sleep".to_owned(),
            humidifier::set_mode(&Mode::Sleep),
            Timing::Now
        ))
    );
}

#[wasm_test]
fn the_selected_mode_wears_blue_only_while_the_humidifier_is_on() {
    let accent = |state| {
        chips(&tile_for(&humidifier(state, vec![])))
            .expect("BUG: three modes fit as chips")
            .chips[1]
            .accent
    };
    assert_eq!(accent("on"), Some(Accent::Blue.color()));
    assert_eq!(accent("off"), None);
}

#[wasm_test]
fn a_humidifier_without_modes_has_no_mode_row() {
    let plain = humidifier("on", vec![number("supported_features", 0.0)]);
    assert!(chips(&tile_for(&plain)).is_none() && picker(&tile_for(&plain)).is_none());
}
