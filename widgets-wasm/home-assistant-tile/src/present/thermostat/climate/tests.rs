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
use crate::interaction::pending::{Pending, Slot};
use crate::present::Reach;
use crate::view::blocks::chips::Chips;
use crate::view::blocks::stepper::{Stepper, Touched, Track};
use bmc_wasm_sdk::wasm_test;
use home_assistant::{AttributeValue, CallId, RequestError, ServiceCall};

const SMALL: (u32, u32) = SIZES[0].0;
const MEDIUM: (u32, u32) = SIZES[1].0;
const LARGE: (u32, u32) = SIZES[2].0;
const FULL: (u32, u32) = SIZES[3].0;
/// Target temperature, turn off and turn on.
const THERMOSTAT_FEATURES: f64 = 385.0;

fn set_mode(mode: HvacMode, timing: Timing) -> Request {
    Request::choice(
        MODE,
        mode.name().to_owned(),
        climate::set_hvac_mode(mode),
        timing,
    )
}

const CELSIUS: Option<Unit> = Some(Unit::Celsius);

fn number(name: &str, value: f64) -> (&str, AttributeValue) {
    (name, AttributeValue::Number(value))
}

fn modes(modes: &[&str]) -> (&'static str, AttributeValue) {
    (
        "hvac_modes",
        AttributeValue::List(modes.iter().map(|mode| (*mode).to_owned()).collect()),
    )
}

/// A heat-only thermostat at 20.8 °C, heating to 21.5 °C, with an extra attribute or two.
fn heating(extra: Vec<(&str, AttributeValue)>) -> Entity {
    let mut attributes = vec![
        number("current_temperature", 20.8),
        number("temperature", 21.5),
        number("min_temp", 7.0),
        number("max_temp", 35.0),
        number("supported_features", THERMOSTAT_FEATURES),
        ("hvac_action", AttributeValue::Text("heating".to_owned())),
        modes(&["heat", "off"]),
    ];
    attributes.extend(extra);
    Entity::reporting("heat", attributes)
}

fn state(entity: &Entity) -> State {
    State::read(entity, CELSIUS)
}

fn tile_with(state: &State, pending: &Pending, gesture: &Gesture, size: (u32, u32)) -> Tile {
    Tile::new(
        state,
        &fixtures::context(pending, gesture, "Living room", (None, Reach::Ready), size),
    )
}

fn tile(state: &State, size: (u32, u32)) -> Tile {
    tile_with(
        state,
        &Pending::default(),
        &Gesture::new(OnTap::Fires, None),
        size,
    )
}

fn line(tile: &Tile) -> Line {
    tile.card
        .line
        .clone()
        .expect("BUG: a thermostat's card always has a line")
}

fn state_line(text: &str) -> Line {
    Line::State(text.to_owned())
}

fn target(tile: &Tile) -> Stepper {
    tile.rows
        .target(tile.one())
        .expect("BUG: the tile shows its target")
}

fn chips(tile: &Tile) -> Option<Chips> {
    tile.rows.mode_chips(tile.modes.as_ref())
}

fn picker(tile: &Tile) -> Option<Stepper> {
    tile.rows.mode_picker(tile.modes.as_ref())
}

fn unsendable(_: Slot, _: &ServiceCall) -> Result<CallId, RequestError> {
    Err(RequestError::NotConnected)
}

#[wasm_test]
fn the_line_tells_what_the_device_is_doing_and_the_current_temperature() {
    let heating = state(&heating(vec![]));
    assert_eq!(
        line(&tile(&heating, MEDIUM)),
        state_line("Heating · 20,8 °C")
    );
    let idle = state(&heating_with_action("idle"));
    assert_eq!(line(&tile(&idle, SMALL)), state_line("Idle · 20,8 °C"));
    let stopped = state(&heating_with_action("off"));
    assert_eq!(
        line(&tile(&stopped, SMALL)),
        state_line("Off · 20,8 °C"),
        "an action of off is told as any other, though the mode is heat"
    );
    let silent = State {
        action: None,
        ..heating.clone()
    };
    assert_eq!(
        line(&tile(&silent, LARGE)),
        state_line("Heat · 20,8 °C"),
        "without an action, the mode"
    );
}

fn heating_with_action(action: &str) -> Entity {
    heating(vec![(
        "hvac_action",
        AttributeValue::Text(action.to_owned()),
    )])
}

#[wasm_test]
fn a_fullscreen_card_shows_the_current_temperature_large_rather_than_on_the_line() {
    let tile = tile(&state(&heating(vec![])), FULL);
    assert_eq!(line(&tile), state_line("Heating"));
    assert_eq!(tile.reading, Reading::Words(unbroken("20,8 °C")));
}

#[wasm_test]
fn the_tile_wears_the_colour_of_its_mode_and_none_while_off() {
    let heat = tile(&state(&heating(vec![])), MEDIUM);
    assert_eq!(heat.card.color, Some(Accent::DeepOrange));
    let off = tile(&state(&Entity::reporting("off", vec![])), MEDIUM);
    assert_eq!(off.card.color, None);
    assert_eq!(off.card.disc, Disc::Bare);
    let mut pending = Pending::default();
    pending.submit(set_mode(HvacMode::Cool, Timing::Now), |_, _| {
        Ok(CallId::from_raw(1))
    });
    let asked = tile_with(
        &state(&heating(vec![modes(&["heat", "cool", "off"])])),
        &pending,
        &Gesture::new(OnTap::Fires, None),
        MEDIUM,
    );
    assert_eq!(
        asked.card.color,
        Some(Accent::DeepOrange),
        "the mode Home Assistant reports, until it reports the one asked for"
    );
    assert_eq!(
        chips(&asked).map(|chips| chips.selected),
        Some(Some(1)),
        "the row shows the mode asked for at once"
    );
}

#[wasm_test]
fn off_on_its_way_changes_the_rows_but_not_the_heading() {
    let state = state(&heating(vec![modes(&["heat", "off"])]));
    let mut pending = Pending::default();
    pending.submit(set_mode(HvacMode::Off, Timing::Now), |_, _| {
        Ok(CallId::from_raw(1))
    });
    let tile = tile_with(&state, &pending, &Gesture::new(OnTap::Fires, None), MEDIUM);
    assert_eq!(line(&tile), state_line("Heating · 20,8 °C"));
    assert_eq!(tile.card.disc, Disc::Tinted);
    assert_eq!(target(&tile).track, Track::Value("Off".to_owned()));
}

#[wasm_test]
fn a_step_moves_the_target_by_the_step_within_the_bounds_once_the_taps_stop() {
    let tile = tile(&state(&heating(vec![])), MEDIUM);
    let stepper = target(&tile);
    assert_eq!(stepper.track, Track::Value("21,5 °C".to_owned()));
    assert_eq!(
        tile.asked(&stepper.tap(Touched::Up)),
        Some(Request::number(
            TARGET,
            22.0,
            climate::set_temperature(22.0, 1),
            Timing::AfterTaps
        ))
    );
    let at_max = tile_for(&heating(vec![number("temperature", 35.0)]));
    let stepper = target(&at_max);
    assert!(stepper.down && !stepper.up, "nothing above the maximum");
    assert_eq!(at_max.asked(&stepper.tap(Touched::Up)), None);
}

fn tile_for(entity: &Entity) -> Tile {
    tile(&state(entity), MEDIUM)
}

#[wasm_test]
fn the_entitys_step_sets_how_far_and_to_how_many_places() {
    let tenths = heating(vec![
        number("target_temp_step", 0.1),
        number("temperature", 20.0),
    ]);
    let mut pending = Pending::default();
    let mut asked = Vec::new();
    for _ in 0..3 {
        let stepped = tile_with(
            &state(&tenths),
            &pending,
            &Gesture::new(OnTap::Fires, None),
            MEDIUM,
        );
        let request = stepped
            .asked(&target(&stepped).tap(Touched::Up))
            .expect("BUG: room to step up");
        pending.submit(request.clone(), unsendable);
        asked.push(request);
    }
    let tenth = |value: f32| {
        Request::number(
            TARGET,
            value,
            climate::set_temperature(rounded(f64::from(value), 1), 1),
            Timing::AfterTaps,
        )
    };
    assert_eq!(
        asked,
        vec![tenth(20.1), tenth(20.2), tenth(20.3)],
        "each step on a tenth, never 20.200000000000003"
    );
    assert_eq!(
        target(&tile_for(&tenths)).track,
        Track::Value("20,0 °C".to_owned()),
        "as many places as the step has"
    );
}

#[wasm_test]
fn a_step_past_a_bound_lands_on_it() {
    let asked = |from: f64, touched: Touched| {
        let tile = tile_for(&heating(vec![number("temperature", from)]));
        tile.asked(&target(&tile).tap(touched))
    };
    assert_eq!(
        asked(34.8, Touched::Up),
        Some(Request::number(
            TARGET,
            35.0,
            climate::set_temperature(35.0, 1),
            Timing::AfterTaps
        ))
    );
    assert_eq!(
        asked(7.2, Touched::Down),
        Some(Request::number(
            TARGET,
            7.0,
            climate::set_temperature(7.0, 1),
            Timing::AfterTaps
        ))
    );
}

/// A thermostat that holds 7 to 32 °C, in a Home Assistant that shows Fahrenheit, at `temperature`.
fn celsius_inside(temperature: f64) -> State {
    State::read(
        &heating(vec![
            number("temperature", temperature),
            number("min_temp", 44.6),
            number("max_temp", 89.6),
        ]),
        Some(Unit::Fahrenheit),
    )
}

#[wasm_test]
fn a_bound_off_the_step_stops_the_target_at_the_last_step_inside_it() {
    let below_max = tile(&celsius_inside(88.0), MEDIUM);
    assert_eq!(
        below_max.asked(&target(&below_max).tap(Touched::Up)),
        Some(Request::number(
            TARGET,
            89.0,
            climate::set_temperature(89.0, 0),
            Timing::AfterTaps
        ))
    );
    assert!(
        !target(&tile(&celsius_inside(89.0), MEDIUM)).up,
        "90 is past 89.6, which Home Assistant refuses"
    );
    assert!(
        !target(&tile(&celsius_inside(45.0), MEDIUM)).down,
        "44 is below 44.6, and 44.6 would go out as 45 again"
    );
}

#[wasm_test]
fn a_thermostat_that_is_off_shows_off_in_place_of_the_target_and_does_not_step() {
    let entity = Entity::reporting(
        "off",
        vec![
            number("supported_features", THERMOSTAT_FEATURES),
            modes(&["heat", "off"]),
        ],
    );
    let tile = tile_for(&entity);
    let stepper = target(&tile);
    assert_eq!(stepper.track, Track::Value("Off".to_owned()));
    assert!(!stepper.down && !stepper.up);
    assert_eq!(line(&tile), state_line("Off"));
}

#[wasm_test]
fn nothing_shows_in_degrees_or_steps_before_the_unit_is_known() {
    let awaiting = State::read(&heating(vec![]), None);
    let tile = tile(&awaiting, MEDIUM);
    let stepper = target(&tile);
    assert_eq!(stepper.track, Track::Value(EMDASH.to_owned()));
    assert_eq!(tile.asked(&stepper.tap(Touched::Up)), None);
    assert_eq!(line(&tile), state_line("Heating"));
}

/// Target range, turn off and turn on.
const RANGE_FEATURES: f64 = 386.0;

/// A heat/cool thermostat holding 21 to 24 °C, idle, with an extra attribute or two.
fn ranged(extra: Vec<(&str, AttributeValue)>) -> Entity {
    let mut attributes = vec![
        number("current_temperature", 23.0),
        number("target_temp_low", 21.0),
        number("target_temp_high", 24.0),
        number("min_temp", 7.0),
        number("max_temp", 35.0),
        number("supported_features", RANGE_FEATURES),
        ("hvac_action", AttributeValue::Text("idle".to_owned())),
        modes(&["heat_cool", "off"]),
    ];
    attributes.extend(extra);
    Entity::reporting("heat_cool", attributes)
}

fn range_of(tile: &Tile) -> RangeStepper {
    tile.range().expect("BUG: the tile shows a range")
}

fn range_request(low: f32, high: f32) -> Request {
    Request::range(
        TARGET,
        RangeEnds { low, high },
        climate::set_temperature_range(
            TargetRange {
                low: f64::from(low),
                high: f64::from(high),
            },
            1,
        ),
        Timing::AfterTaps,
    )
}

#[wasm_test]
fn the_low_end_is_selected_first_even_while_cooling() {
    let cooling = ranged(vec![(
        "hvac_action",
        AttributeValue::Text("cooling".to_owned()),
    )]);
    assert_eq!(range_of(&tile_for(&cooling)).selected, End::Low);
    let (pending, gesture) = (Pending::default(), Gesture::new(OnTap::Fires, None));
    let picked = Tile::new(
        &state(&cooling),
        &Context {
            selected_range_end: Some(End::High),
            ..fixtures::context(
                &pending,
                &gesture,
                "Living room",
                (None, Reach::Ready),
                MEDIUM,
            )
        },
    );
    assert_eq!(
        range_of(&picked).selected,
        End::High,
        "the end the user picked"
    );
}

#[wasm_test]
fn a_tap_on_the_other_end_selects_it() {
    let tile = tile_for(&ranged(vec![]));
    let range = range_of(&tile);
    assert_eq!(
        tile.touched(&range.tap(range_stepper::Touched::Select(End::High))),
        Some(Outcome::Select(End::High))
    );
}

#[wasm_test]
fn a_step_moves_the_selected_end_and_sends_both_once_the_taps_stop() {
    let tile = tile_for(&ranged(vec![]));
    let range = range_of(&tile);
    assert_eq!(
        (range.low.value.as_str(), range.high.number.as_str()),
        (unbroken("21,0 °C").as_str(), "24,0")
    );
    assert_eq!(
        tile.touched(&range.tap(range_stepper::Touched::Up)),
        Some(Outcome::Request(range_request(21.5, 24.0)))
    );
}

#[wasm_test]
fn an_end_stops_at_the_other_end_and_at_the_bounds() {
    let pinched = tile_for(&ranged(vec![number("target_temp_low", 24.0)]));
    let range = range_of(&pinched);
    assert!(
        range.down && !range.up,
        "the low end cannot pass the high one"
    );
    assert_eq!(pinched.range_after(Direction::Up), None);

    let (pending, gesture) = (Pending::default(), Gesture::new(OnTap::Fires, None));
    let at_max = Tile::new(
        &state(&ranged(vec![number("target_temp_high", 35.0)])),
        &Context {
            selected_range_end: Some(End::High),
            ..fixtures::context(
                &pending,
                &gesture,
                "Living room",
                (None, Reach::Ready),
                MEDIUM,
            )
        },
    );
    let range = range_of(&at_max);
    assert!(range.down && !range.up, "nothing above the maximum");
    let at_min = tile_for(&ranged(vec![number("target_temp_low", 7.0)]));
    assert!(!range_of(&at_min).down, "nothing below the minimum");
}

/// A heat/cool thermostat that holds Celsius, in a Home Assistant that shows Fahrenheit, from `low` to `high`.
fn ranged_celsius_inside(low: f64, high: f64) -> State {
    State::read(
        &ranged(vec![
            number("target_temp_low", low),
            number("target_temp_high", high),
            number("min_temp", 44.6),
            number("max_temp", 89.6),
        ]),
        Some(Unit::Fahrenheit),
    )
}

fn fahrenheit_range_request(low: f32, high: f32) -> Request {
    Request::range(
        TARGET,
        RangeEnds { low, high },
        climate::set_temperature_range(
            TargetRange {
                low: rounded(f64::from(low), 1),
                high: rounded(f64::from(high), 1),
            },
            1,
        ),
        Timing::AfterTaps,
    )
}

#[wasm_test]
fn the_end_not_stepped_goes_back_as_reported_through_a_run_of_taps() {
    let state = ranged_celsius_inside(69.8, 75.2);
    let mut pending = Pending::default();
    let step_up = |pending: &Pending| {
        let tile = tile_with(&state, pending, &Gesture::new(OnTap::Fires, None), MEDIUM);
        match tile.touched(&range_of(&tile).tap(range_stepper::Touched::Up)) {
            Some(Outcome::Request(request)) => request,
            other => panic!("BUG: room to step the low end up, got {other:?}"),
        }
    };
    let first = step_up(&pending);
    assert_eq!(
        first,
        fahrenheit_range_request(70.0, 75.2),
        "the low end on the next step, the high one still 75.2 rather than 75"
    );
    pending.submit(first, unsendable);
    assert_eq!(
        step_up(&pending),
        fahrenheit_range_request(71.0, 75.2),
        "the high end read back from the run as it was asked for"
    );
}

#[wasm_test]
fn an_end_stops_at_the_last_step_short_of_the_other() {
    assert!(
        !range_of(&tile(&ranged_celsius_inside(71.0, 71.6), MEDIUM)).up,
        "72 is past the high end's 71.6"
    );
}

#[wasm_test]
fn a_range_asked_for_shows_faint_until_confirmed() {
    let mut pending = Pending::default();
    pending.submit(range_request(21.5, 24.0), unsendable);
    let tile = tile_with(
        &state(&ranged(vec![])),
        &pending,
        &Gesture::new(OnTap::Fires, None),
        MEDIUM,
    );
    let range = range_of(&tile);
    assert_eq!(range.low.value, unbroken("21,5 °C"));
    assert!(range.pending);
}

#[wasm_test]
fn the_one_target_wins_over_a_range() {
    let both = ranged(vec![
        number("temperature", 22.0),
        number("supported_features", RANGE_FEATURES + 1.0),
    ]);
    let tile = tile_for(&both);
    assert!(tile.range().is_none());
    assert_eq!(target(&tile).track, Track::Value("22,0 °C".to_owned()));
}

#[wasm_test]
fn a_range_without_the_range_feature_shows_as_it_is_and_does_not_step() {
    let entity = ranged(vec![number("supported_features", THERMOSTAT_FEATURES)]);
    let stepper = target(&tile_for(&entity));
    assert_eq!(stepper.track, Track::Value("21,0–24,0 °C".to_owned()));
    assert!(!stepper.down && !stepper.up);
}

#[wasm_test]
fn a_2x1_card_widens_the_selected_end_and_a_larger_one_halves_the_row() {
    assert_eq!(
        range_of(&tile_for(&ranged(vec![]))).layout,
        Layout::Expanded
    );
    let large = tile(&state(&ranged(vec![])), LARGE);
    assert_eq!(range_of(&large).layout, Layout::Even);
}

#[wasm_test]
fn the_modes_come_in_the_frontends_tile_order_and_a_chip_sets_one_at_once() {
    let tile = tile_for(&heating(vec![modes(&["auto", "heat", "cool", "off"])]));
    let chips = chips(&tile).expect("BUG: four modes fit as chips");
    let labels: Vec<&str> = chips.chips.iter().map(|chip| chip.label.as_str()).collect();
    assert_eq!(labels, ["Off", "Cool", "Heat", "Auto"]);
    assert_eq!(chips.selected, Some(2));
    assert_eq!(
        tile.asked(&chips.tap(1)),
        Some(set_mode(HvacMode::Cool, Timing::Now))
    );
}

#[wasm_test]
fn off_drops_a_target_still_waiting_once_it_goes() {
    let state = state(&heating(vec![modes(&["heat", "off"])]));
    let gesture = Gesture::new(OnTap::Fires, None);
    let mut pending = Pending::default();
    let heating = tile_with(&state, &pending, &gesture, MEDIUM);
    let raised = heating
        .asked(&target(&heating).tap(Touched::Up))
        .expect("BUG: room to raise the target");
    pending.submit(raised, unsendable);
    let tile = tile_with(&state, &pending, &gesture, MEDIUM);
    let chips = chips(&tile).expect("BUG: two modes fit as chips");
    let off = tile.asked(&chips.tap(0)).expect("BUG: off is offered");
    assert_eq!(
        off,
        set_mode(HvacMode::Off, Timing::Now).superseding_once_sent(&[TARGET])
    );
    pending.submit(off, |_, _| Ok(CallId::from_raw(1)));
    assert_eq!(
        pending.number(TARGET),
        None,
        "the target would turn it on again"
    );
}

#[wasm_test]
fn a_mode_other_than_off_keeps_a_target_still_waiting() {
    let tile = tile_for(&heating(vec![modes(&["heat", "cool", "off"])]));
    let chips = chips(&tile).expect("BUG: three modes fit as chips");
    assert_eq!(
        tile.asked(&chips.tap(1)),
        Some(set_mode(HvacMode::Cool, Timing::Now))
    );
}

#[wasm_test]
fn more_modes_than_fit_as_chips_take_a_picker_that_sends_once_the_taps_stop() {
    let all = [
        "off",
        "fan_only",
        "dry",
        "cool",
        "heat",
        "heat_cool",
        "auto",
    ];
    let narrow = tile_for(&heating(vec![modes(&all)]));
    assert_eq!(chips(&narrow), None, "seven modes do not fit a 2x1 row");
    let picker = picker(&narrow).expect("BUG: a picker in their place");
    assert_eq!(picker.track, Track::Value("Heat".to_owned()));
    assert_eq!(
        narrow.asked(&picker.tap(Touched::Up)),
        Some(set_mode(HvacMode::HeatCool, Timing::AfterTaps))
    );
    let wide = tile(&state(&heating(vec![modes(&all)])), FULL);
    assert!(chips(&wide).is_some(), "a fullscreen row fits all seven");
}

#[wasm_test]
fn the_card_toggles_only_a_thermostat_that_turns_both_off_and_on() {
    let fired = |tile: &Tile| matches!(tile.card_action(), CardAction::Ready(_));
    assert!(fired(&tile_for(&heating(vec![]))));
    let turns_off_only = heating(vec![number("supported_features", 129.0)]);
    assert_eq!(tile_for(&turns_off_only).card_action(), CardAction::None);
    let mut pending = Pending::default();
    pending.submit(Request::no_value(TOGGLE, climate::toggle()), |_, _| {
        Ok(CallId::from_raw(1))
    });
    let toggling = tile_with(
        &state(&heating(vec![])),
        &pending,
        &Gesture::new(OnTap::Fires, None),
        MEDIUM,
    );
    assert_eq!(
        toggling.card_action(),
        CardAction::Blocked,
        "two toggles would cancel"
    );
}

#[wasm_test]
fn the_card_drops_a_target_still_waiting_to_be_sent() {
    let heating = state(&heating(vec![]));
    let stepped = tile(&heating, MEDIUM);
    let mut pending = Pending::default();
    pending.submit(
        stepped
            .asked(&target(&stepped).tap(Touched::Up))
            .expect("BUG: room to step up"),
        unsendable,
    );
    let CardAction::Ready(toggle) = tile_with(
        &heating,
        &pending,
        &Gesture::new(OnTap::Fires, None),
        MEDIUM,
    )
    .card_action() else {
        panic!("BUG: a thermostat that turns off and on has a card action");
    };
    pending.submit(toggle, |_, _| Ok(CallId::from_raw(1)));
    assert_eq!(pending.number(TARGET), None, "it no longer applies");
}

#[wasm_test]
fn a_thermostat_in_no_known_mode_says_so() {
    let tile = tile_for(&Entity::reporting("unknown", vec![]));
    assert_eq!(line(&tile), state_line("Unknown"));
    assert_eq!(tile.card.mark, Some(Mark::Unknown));
    assert_eq!(
        tile.card.disc,
        Disc::Bare,
        "as a switch in no known position"
    );
}

#[wasm_test]
fn a_1x1_card_has_no_rows_and_a_wider_one_shows_the_target_before_the_modes() {
    let rows = |size| tile(&state(&heating(vec![])), size).rows.shown;
    assert_eq!(rows(SMALL), []);
    assert_eq!(rows(MEDIUM), [Row::Target, Row::Modes]);
}

#[wasm_test]
fn with_neither_a_tap_nor_a_hold_set_it_shows_its_state_undimmed_and_its_rows_still_act() {
    let neither = Gesture::new(OnTap::Nothing, None);
    let tile = tile_with(
        &state(&heating(vec![])),
        &Pending::default(),
        &neither,
        MEDIUM,
    );
    assert_eq!(tile.card_action(), CardAction::Unset);
    assert_eq!(line(&tile), state_line("Heating · 20,8 °C"));
    assert_eq!(tile.card.action, None, "a dimmed icon reads as unusable");
    assert!(tile.asked(&target(&tile).tap(Touched::Up)).is_some());
}
