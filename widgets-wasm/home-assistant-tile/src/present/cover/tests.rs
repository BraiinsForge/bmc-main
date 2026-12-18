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
use crate::interaction::pending::Pending;
use crate::present::Reach;
use bmc_wasm_sdk::wasm_test;
use home_assistant::{AttributeValue, CallId};

const SMALL: (u32, u32) = SIZES[0].0;
const MEDIUM: (u32, u32) = SIZES[1].0;
const FULL: (u32, u32) = SIZES[3].0;

/// `supported_features`: open 1, close 2, a position 4, stop 8.
const OPEN_CLOSE: f64 = 3.0;
const OPEN_CLOSE_STOP: f64 = 11.0;
const ALL: f64 = 15.0;
const POSITION_ONLY: f64 = 4.0;
const OPEN: f64 = 1.0;
const CLOSE: f64 = 2.0;

fn entity(state: &str, features: f64, mut attributes: Vec<(&str, AttributeValue)>) -> Entity {
    attributes.push(("supported_features", AttributeValue::Number(features)));
    Entity::tracked(state, attributes, cover::ATTRIBUTES)
}

fn position(percent: f64) -> (&'static str, AttributeValue) {
    ("current_position", AttributeValue::Number(percent))
}

fn class(name: &str) -> (&'static str, AttributeValue) {
    ("device_class", AttributeValue::Text(name.to_owned()))
}

/// A cover with every feature in `state` at `percent`.
fn at(state: &str, percent: f64) -> Entity {
    entity(state, ALL, vec![position(percent)])
}

fn tile_with(
    kind: Kind,
    entity: &Entity,
    pending: &Pending,
    gesture: &Gesture,
    (reach, size): (Reach, (u32, u32)),
) -> Tile {
    let context = fixtures::context(pending, gesture, "Garage", (None, reach), size);
    Tile::new(&State::read(kind, entity), &context)
}

fn tap() -> Gesture {
    Gesture::new(OnTap::Fires, None)
}

fn tile(kind: Kind, entity: &Entity) -> Tile {
    let ready = (Reach::Ready, FULL);
    tile_with(kind, entity, &Pending::default(), &tap(), ready)
}

fn sized(entity: &Entity, size: (u32, u32)) -> Tile {
    let ready = (Reach::Ready, size);
    tile_with(Kind::Cover, entity, &Pending::default(), &tap(), ready)
}

fn waiting(entity: &Entity, pending: &Pending) -> Tile {
    tile_with(Kind::Cover, entity, pending, &tap(), (Reach::Ready, FULL))
}

fn shown_commands(tile: &Tile) -> Vec<Command> {
    tile.commands.iter().map(|offer| offer.command).collect()
}

fn chip_of(tile: &Tile, command: Command) -> (Chips, usize) {
    let chips = tile.commands().expect("BUG: the tile shows its commands");
    let at = tile
        .commands
        .iter()
        .position(|offer| offer.command == command)
        .expect("BUG: the tile offers that command");
    (chips, at)
}

fn enabled(tile: &Tile, command: Command) -> bool {
    let (chips, at) = chip_of(tile, command);
    chips.chips[at].enabled
}

fn press(tile: &Tile, command: Command) -> Option<Request> {
    let (chips, at) = chip_of(tile, command);
    tile.asked(&chips.tap(at))
}

fn stepper(tile: &Tile) -> Stepper {
    tile.position().expect("BUG: the tile shows the position")
}

fn step(tile: &Tile, touched: Touched) -> Option<Request> {
    tile.asked(&stepper(tile).tap(touched))
}

fn service(request: Option<&Request>) -> Option<(&'static str, &'static str)> {
    request.map(|request| (request.call().domain, request.call().service))
}

fn fired(tile: &Tile) -> Option<Request> {
    match tile.card_action() {
        CardAction::Ready(request) => Some(request),
        CardAction::None | CardAction::Blocked | CardAction::Unset => None,
    }
}

fn line_of(tile: &Tile) -> String {
    let Some(Line::State(text)) = &tile.card.line else {
        panic!("BUG: the line tells a state, not {:?}", tile.card.line);
    };
    text.clone()
}

#[wasm_test]
fn the_commands_follow_the_features_in_the_frontends_order() {
    assert_eq!(
        shown_commands(&tile(Kind::Cover, &at("open", 42.0))),
        [Command::Open, Command::Stop, Command::Close]
    );
    assert_eq!(
        shown_commands(&tile(Kind::Valve, &at("open", 42.0))),
        [Command::Close, Command::Stop, Command::Open],
        "a valve's card feature puts close first"
    );
    assert_eq!(
        shown_commands(&tile(Kind::Cover, &entity("open", OPEN_CLOSE, vec![]))),
        [Command::Open, Command::Close]
    );
    let position_only = tile(Kind::Cover, &entity("open", POSITION_ONLY, vec![]));
    assert_eq!(position_only.commands(), None);
    assert!(position_only.position().is_some());
}

#[wasm_test]
fn a_command_with_nothing_to_do_is_dimmed() {
    let open = tile(Kind::Cover, &at("open", 100.0));
    assert!(!enabled(&open, Command::Open), "fully open");
    assert!(enabled(&open, Command::Stop));
    assert!(enabled(&open, Command::Close));
    let closing = tile(Kind::Cover, &at("closing", 42.0));
    assert!(!enabled(&closing, Command::Close), "already closing");
    assert!(enabled(&closing, Command::Open));
}

#[wasm_test]
fn an_assumed_state_keeps_every_command() {
    let assumed = entity(
        "open",
        ALL,
        vec![
            position(100.0),
            ("assumed_state", AttributeValue::Bool(true)),
        ],
    );
    let tile = tile(Kind::Cover, &assumed);
    for command in [Command::Open, Command::Stop, Command::Close] {
        assert!(enabled(&tile, command), "{command:?}");
    }
}

#[wasm_test]
fn a_valve_without_a_position_that_says_open_offers_no_open() {
    let open = entity("open", OPEN_CLOSE_STOP, vec![]);
    assert!(!enabled(&tile(Kind::Valve, &open), Command::Open));
    assert!(
        enabled(&tile(Kind::Cover, &open), Command::Open),
        "a cover without a position is never fully open"
    );
}

#[wasm_test]
fn each_command_calls_its_kinds_service() {
    let calls = [
        (Kind::Cover, Command::Open, ("cover", "open_cover")),
        (Kind::Cover, Command::Stop, ("cover", "stop_cover")),
        (Kind::Cover, Command::Close, ("cover", "close_cover")),
        (Kind::Valve, Command::Open, ("valve", "open_valve")),
        (Kind::Valve, Command::Stop, ("valve", "stop_valve")),
        (Kind::Valve, Command::Close, ("valve", "close_valve")),
    ];
    for (kind, command, call) in calls {
        let request = press(&tile(kind, &at("open", 42.0)), command);
        assert_eq!(
            service(request.as_ref()),
            Some(call),
            "{kind:?} {command:?}"
        );
    }
}

#[wasm_test]
fn a_command_drops_a_position_still_waiting_for_the_taps() {
    let mut pending = Pending::default();
    pending.submit(
        Kind::Cover.move_to(Position::from_percent(70), Timing::AfterTaps),
        |_, _| Ok(CallId::from_raw(1)),
    );
    pending.submit(Kind::Cover.command(Command::Stop), |_, _| {
        Ok(CallId::from_raw(1))
    });
    assert_eq!(
        pending.number(POSITION),
        None,
        "it would undo the stop once sent"
    );
}

#[wasm_test]
fn a_command_on_its_way_does_not_hold_back_the_next() {
    let mut pending = Pending::default();
    pending.submit(Kind::Cover.command(Command::Open), |_, _| {
        Ok(CallId::from_raw(1))
    });
    let tile = waiting(&at("opening", 42.0), &pending);
    assert!(enabled(&tile, Command::Stop));
    assert_eq!(
        press(&tile, Command::Stop),
        Some(Kind::Cover.command(Command::Stop))
    );
}

#[wasm_test]
fn the_command_icons_follow_the_device_class() {
    let icons = |kind, attributes| {
        let tile = tile(kind, &entity("open", OPEN_CLOSE_STOP, attributes));
        let chips = tile.commands().expect("BUG: the tile shows its commands");
        chips
            .chips
            .iter()
            .map(|chip| chip.icon.expect("BUG: a command has an icon"))
            .collect::<Vec<_>>()
    };
    let cases = [
        (vec![], [&ARROW_UP, &STOP, &ARROW_DOWN]),
        (vec![class("garage")], [&ARROW_UP, &STOP, &ARROW_DOWN]),
        (vec![class("door")], [&DOOR_OPEN, &STOP, &DOOR_CLOSED]),
        (vec![class("gate")], [&GATE_OPEN, &STOP, &GATE]),
        (
            vec![class("curtain")],
            [&ARROW_EXPAND_HORIZONTAL, &STOP, &ARROW_COLLAPSE_HORIZONTAL],
        ),
        (vec![class("awning")], [&ARROW_DOWN, &STOP, &ARROW_UP]),
    ];
    for (attributes, expected) in cases {
        assert_eq!(
            icons(Kind::Cover, attributes.clone()),
            expected.map(Icon),
            "{attributes:?}"
        );
    }
    assert_eq!(
        icons(Kind::Valve, vec![]),
        [&VALVE_CLOSED, &STOP, &VALVE_OPEN].map(Icon)
    );
}

fn icon_of(kind: Kind, class_name: Option<&str>, state: &str) -> Icon {
    let attributes = class_name.map(class).into_iter().collect();
    tile(kind, &entity(state, ALL, attributes)).card.icon
}

#[wasm_test]
fn a_covers_icon_follows_its_device_class_and_state() {
    let cases = [
        (None, "open", &DOCK_TOP),
        (None, "closed", &CARD),
        (Some("blind"), "open", &BLINDS_HORIZONTAL),
        (Some("blind"), "closed", &BLINDS_HORIZONTAL_CLOSED),
        (Some("damper"), "open", &CIRCLE),
        (Some("damper"), "closed", &CIRCLE_SLICE_8),
        (Some("garage"), "open", &GARAGE_OPEN),
        (Some("garage"), "closed", &GARAGE),
        (Some("garage"), "opening", &ARROW_UP_BOX),
        (Some("garage"), "closing", &ARROW_DOWN_BOX),
        (Some("shade"), "open", &ROLLER_SHADE),
        (Some("shade"), "closed", &ROLLER_SHADE_CLOSED),
        (Some("shutter"), "open", &WINDOW_SHUTTER_OPEN),
        (Some("shutter"), "closed", &WINDOW_SHUTTER),
        (Some("window"), "open", &WINDOW_OPEN_VARIANT),
        (Some("window"), "closed", &WINDOW_CLOSED_VARIANT),
    ];
    for (class_name, state, expected) in cases {
        assert_eq!(
            icon_of(Kind::Cover, class_name, state),
            Icon(expected),
            "{class_name:?} {state}"
        );
    }
}

#[wasm_test]
fn a_cover_that_folds_slides_or_swings_wears_its_own_moving_icons() {
    let cases = [
        (Some("awning"), "open", &AWNING),
        (Some("awning"), "closed", &AWNING_OUTLINE),
        (Some("awning"), "opening", &ARROW_EXPAND_DOWN),
        (Some("awning"), "closing", &ARROW_COLLAPSE_UP),
        (Some("curtain"), "open", &CURTAINS),
        (Some("curtain"), "closed", &CURTAINS_CLOSED),
        (Some("curtain"), "opening", &ARROW_SPLIT_VERTICAL),
        (Some("curtain"), "closing", &ARROW_COLLAPSE_HORIZONTAL),
        (Some("door"), "closed", &DOOR_CLOSED),
        (Some("door"), "closing", &DOOR_OPEN),
        (Some("gate"), "unknown", &GATE_OPEN),
        (Some("gate"), "closed", &GATE),
        (Some("gate"), "opening", &ARROW_SPLIT_VERTICAL),
        (Some("gate"), "closing", &ARROW_COLLAPSE_HORIZONTAL),
    ];
    for (class_name, state, expected) in cases {
        assert_eq!(
            icon_of(Kind::Cover, class_name, state),
            Icon(expected),
            "{class_name:?} {state}"
        );
    }
}

#[wasm_test]
fn a_valves_icon_follows_its_device_class_and_state() {
    let cases = [
        (None, "open", &VALVE_OPEN),
        (None, "opening", &VALVE),
        (Some("water"), "closed", &VALVE_CLOSED),
        (Some("gas"), "open", &METER_GAS),
        (Some("gas"), "closed", &METER_GAS),
    ];
    for (class_name, state, expected) in cases {
        assert_eq!(
            icon_of(Kind::Valve, class_name, state),
            Icon(expected),
            "{class_name:?} {state}"
        );
    }
}

#[wasm_test]
fn before_its_state_is_known_it_wears_the_icon_of_one_without_a_device_class() {
    assert_eq!(Kind::Cover.icon(), Icon(&DOCK_TOP));
    assert_eq!(Kind::Valve.icon(), Icon(&VALVE_OPEN));
}

#[wasm_test]
fn a_step_lands_on_the_next_ten_once_the_taps_stop() {
    let cases = [
        (42.0, Touched::Up, 50),
        (50.0, Touched::Up, 60),
        (95.0, Touched::Up, 100),
        (42.0, Touched::Down, 40),
        (40.0, Touched::Down, 30),
        (5.0, Touched::Down, 0),
    ];
    for (from, touched, to) in cases {
        assert_eq!(
            step(&tile(Kind::Cover, &at("open", from)), touched),
            Some(Kind::Cover.move_to(Position::from_percent(to), Timing::AfterTaps)),
            "{from} {touched:?}"
        );
    }
}

#[wasm_test]
fn a_tap_on_the_bar_moves_there_at_once() {
    let calls = [
        (Kind::Cover, ("cover", "set_cover_position")),
        (Kind::Valve, ("valve", "set_valve_position")),
    ];
    for (kind, call) in calls {
        let tile = tile(kind, &at("open", 42.0));
        for (share, percent) in [(0.0, 0), (0.424, 42), (1.0, 100)] {
            let request = step(&tile, Touched::Set(share));
            assert_eq!(service(request.as_ref()), Some(call), "{kind:?}");
            assert_eq!(
                request,
                Some(kind.move_to(Position::from_percent(percent), Timing::Now)),
                "{kind:?} {share}"
            );
        }
    }
}

#[wasm_test]
fn the_stepper_stops_at_its_ends_and_without_a_position() {
    let ends = |entity: &Entity| {
        let stepper = stepper(&tile(Kind::Cover, entity));
        (stepper.down, stepper.up)
    };
    assert_eq!(ends(&at("closed", 0.0)), (false, true));
    assert_eq!(ends(&at("open", 100.0)), (true, false));
    assert_eq!(ends(&at("open", 42.0)), (true, true));
    let unreported = entity("open", ALL, vec![]);
    assert_eq!(ends(&unreported), (false, false));
    assert!(matches!(
        stepper(&tile(Kind::Cover, &unreported)).track,
        Track::Level { ref value, .. } if value == UNREPORTED
    ));
}

#[wasm_test]
fn only_a_position_from_a_run_of_taps_is_drawn_faint() {
    let faint = |timing| {
        let mut pending = Pending::default();
        pending.submit(
            Kind::Cover.move_to(Position::from_percent(70), timing),
            |_, _| Ok(CallId::from_raw(1)),
        );
        let stepper = stepper(&waiting(&at("open", 42.0), &pending));
        assert!(matches!(
            stepper.track,
            Track::Level { ref value, .. } if value == "70%"
        ));
        stepper.pending
    };
    assert!(faint(Timing::AfterTaps));
    assert!(!faint(Timing::Now), "a tap on the bar does not flicker");
}

#[wasm_test]
fn the_line_tells_the_position_unless_it_is_closed_or_its_bar_shows() {
    assert_eq!(line_of(&sized(&at("open", 42.0), SMALL)), "Open · 42%");
    assert_eq!(line_of(&sized(&at("open", 100.0), SMALL)), "Open · 100%");
    assert_eq!(line_of(&sized(&at("closed", 0.0), SMALL)), "Closed");
    assert_eq!(
        line_of(&sized(&at("open", 42.0), FULL)),
        "Open",
        "the bar shows it"
    );
    assert_eq!(
        line_of(&sized(&entity("opening", OPEN_CLOSE, vec![]), SMALL)),
        "Opening"
    );
    assert_eq!(
        line_of(&sized(&entity("unknown", OPEN_CLOSE, vec![]), SMALL)),
        "Unknown"
    );
}

#[wasm_test]
fn only_one_that_is_not_closed_wears_its_colour_and_disc() {
    let look = |kind, state| {
        let card = tile(kind, &entity(state, OPEN_CLOSE, vec![])).card;
        (card.color, card.disc)
    };
    for state in ["open", "opening", "closing"] {
        assert_eq!(
            look(Kind::Cover, state),
            (Some(Accent::Purple), Disc::Tinted),
            "{state}"
        );
    }
    assert_eq!(
        look(Kind::Valve, "open"),
        (Some(Accent::Blue), Disc::Tinted)
    );
    assert_eq!(look(Kind::Cover, "closed"), (None, Disc::Bare));
    assert_eq!(look(Kind::Cover, "unknown"), (None, Disc::Bare));
}

#[wasm_test]
fn only_one_in_no_known_state_is_marked_unknown() {
    let mark = |state| {
        tile(Kind::Cover, &entity(state, OPEN_CLOSE, vec![]))
            .card
            .mark
    };
    assert_eq!(mark("unknown"), Some(Mark::Unknown));
    assert_eq!(mark("closed"), None);
}

#[wasm_test]
fn the_card_toggles_one_that_opens_and_closes() {
    for (kind, call) in [
        (Kind::Cover, ("cover", "toggle")),
        (Kind::Valve, ("valve", "toggle")),
    ] {
        let request = fired(&tile(kind, &at("open", 42.0)));
        assert_eq!(service(request.as_ref()), Some(call), "{kind:?}");
    }
    for (features, what) in [
        (OPEN, "open only"),
        (CLOSE, "close only"),
        (POSITION_ONLY, "a position only"),
    ] {
        assert_eq!(
            tile(Kind::Cover, &entity("open", features, vec![])).card_action(),
            CardAction::None,
            "{what}"
        );
    }
}

#[wasm_test]
fn a_toggle_drops_a_position_still_on_its_way() {
    let mut pending = Pending::default();
    pending.submit(
        Kind::Cover.move_to(Position::from_percent(70), Timing::Now),
        |_, _| Ok(CallId::from_raw(1)),
    );
    pending.submit(Kind::Cover.toggle(), |_, _| Ok(CallId::from_raw(1)));
    assert_eq!(pending.number(POSITION), None);
}

#[wasm_test]
fn a_second_toggle_waits_for_the_first_ones_answer() {
    let mut pending = Pending::default();
    pending.submit(Kind::Cover.toggle(), |_, _| Ok(CallId::from_raw(1)));
    assert_eq!(
        waiting(&at("open", 42.0), &pending).card_action(),
        CardAction::Blocked,
        "two toggles would cancel out"
    );
}

#[wasm_test]
fn with_neither_a_tap_nor_a_hold_set_it_shows_its_state_undimmed() {
    let neither = Gesture::new(OnTap::Nothing, None);
    let ready = (Reach::Ready, FULL);
    let tile = tile_with(
        Kind::Cover,
        &at("open", 42.0),
        &Pending::default(),
        &neither,
        ready,
    );
    assert_eq!(tile.card_action(), CardAction::Unset);
    assert_eq!(line_of(&tile), "Open");
    assert_eq!(tile.card.action, None, "a dimmed icon reads as unusable");
}

#[wasm_test]
fn nothing_works_while_the_tile_cannot_act() {
    let unavailable = (Reach::Unavailable, FULL);
    let tile = tile_with(
        Kind::Cover,
        &at("open", 42.0),
        &Pending::default(),
        &tap(),
        unavailable,
    );
    for command in [Command::Open, Command::Stop, Command::Close] {
        assert!(!enabled(&tile, command), "{command:?}");
    }
    let stepper = stepper(&tile);
    assert_eq!((stepper.down, stepper.up), (false, false));
    assert_eq!(tile.card_action(), CardAction::Blocked);
}

#[wasm_test]
fn the_rows_follow_the_room_commands_first() {
    let cover = at("open", 42.0);
    assert!(sized(&cover, SMALL).rows.is_empty(), "the card alone");
    assert_eq!(sized(&cover, MEDIUM).rows, [Row::Commands, Row::Position]);
}
