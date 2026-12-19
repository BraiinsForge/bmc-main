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

use bmc_ui::{Color, Draw, Fill, Node, interaction_keys};

use super::{
    Arrow, ArrowIcons, Clock, Period, Periods, ROW_PITCH, Roll, Step, StepField, Tap, TimeWheel,
    WheelPart, split_roll,
};
use crate::Theme;
use crate::test_support::draws_of;

fn texts(draws: &[Draw]) -> Vec<(&str, Color)> {
    draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Text { text, style, .. } = draw {
                Some((text.as_str(), style.color))
            } else {
                None
            }
        })
        .collect()
}

fn fills(draws: &[Draw]) -> Vec<Color> {
    draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Rect {
                fill: Fill::Solid(color),
                ..
            }
            | Draw::Circle {
                fill: Fill::Solid(color),
                ..
            } = draw
            {
                Some(*color)
            } else {
                None
            }
        })
        .collect()
}

const H12: Clock<'static> = Clock::H12(Periods { am: "AM", pm: "PM" });
const WHEEL: &str = "wheel";

fn key(part: WheelPart) -> String {
    part.key(WHEEL)
}

fn wheel(clock: Clock<'static>, hour: u32) -> TimeWheel<'static> {
    TimeWheel {
        hour,
        minute: 30,
        clock,
        key: WHEEL,
        icons: ArrowIcons {
            up: None,
            down: None,
        },
        pressed: None,
        roll: None,
    }
}

/// The values `field`'s wheel shows, top to bottom.
fn rows(node: &Node, field: StepField) -> Vec<String> {
    let draws =
        draws_of(node, &key(WheelPart::Wheel(field))).expect("BUG: each wheel answers to its key");
    texts(draws)
        .into_iter()
        .map(|(text, _)| text.to_owned())
        .collect()
}

#[test]
fn a_wheel_rolled_past_a_row_shows_the_rows_beyond() {
    let rolled = TimeWheel {
        roll: Some(Roll {
            field: StepField::Minute,
            offset: 2.0 * ROW_PITCH + 30.0,
        }),
        ..wheel(Clock::H24, 6)
    };
    assert_eq!(
        rows(&rolled.view(&Theme::default()), StepField::Minute),
        ["31", "32", "33", "34"]
    );
}

#[test]
fn a_wheel_shows_its_value_between_its_neighbours_wrapping_at_the_end() {
    let node = wheel(Clock::H24, 23).view(&Theme::default());
    assert_eq!(rows(&node, StepField::Hour), ["22", "23", "00"]);
}

#[test]
fn a_12_hour_wheel_reads_midnight_as_twelve_without_a_leading_zero() {
    let node = wheel(H12, 0).view(&Theme::default());
    assert_eq!(rows(&node, StepField::Hour), ["11", "12", "1"]);
}

#[test]
fn a_wheel_rolled_up_brings_in_the_row_below() {
    let rolled = TimeWheel {
        roll: Some(Roll {
            field: StepField::Minute,
            offset: 30.0,
        }),
        ..wheel(Clock::H24, 6)
    };
    let node = rolled.view(&Theme::default());
    assert_eq!(rows(&node, StepField::Minute), ["29", "30", "31", "32"]);
    assert_eq!(
        rows(&node, StepField::Hour),
        ["05", "06", "07"],
        "only the rolled wheel moves"
    );
}

#[test]
fn only_the_pressed_arrow_fills() {
    let theme = Theme::default();
    let pressed = TimeWheel {
        pressed: Some(Arrow {
            field: StepField::Minute,
            step: Step::Up,
        }),
        ..wheel(Clock::H24, 6)
    };
    let node = pressed.view(&theme);
    let fill = |field, step| {
        let arrow = key(WheelPart::Arrow(Arrow { field, step }));
        fills(draws_of(&node, &arrow).expect("BUG: each arrow answers to its key"))
    };
    let pressed = fill(StepField::Minute, Step::Up);
    assert!(
        !pressed.is_empty()
            && pressed
                .iter()
                .all(|&color| color == theme.accent.primary_container)
    );
    assert!(
        fill(StepField::Minute, Step::Down).is_empty()
            && fill(StepField::Hour, Step::Up).is_empty()
    );
}

#[test]
fn a_24_hour_wheel_has_no_am_or_pm() {
    let node = wheel(Clock::H24, 6).view(&Theme::default());
    let keys = interaction_keys(&node);
    assert!(
        !keys.contains(&key(WheelPart::Period(Period::Am)))
            && !keys.contains(&key(WheelPart::Period(Period::Pm)))
    );
}

#[test]
fn noon_moves_the_light_from_the_am_pill_to_the_pm_one() {
    assert_eq!(
        lit_periods(wheel(H12, 11)),
        (true, false),
        "11:00 is in the morning"
    );
    assert_eq!(
        lit_periods(wheel(H12, 12)),
        (false, true),
        "12:00 starts the afternoon"
    );
}

#[test]
fn an_hour_rolled_across_noon_lights_pm_before_the_finger_lifts() {
    let rolled = TimeWheel {
        roll: Some(Roll {
            field: StepField::Hour,
            offset: ROW_PITCH,
        }),
        ..wheel(H12, 11)
    };
    assert_eq!(lit_periods(rolled), (false, true));
}

#[test]
fn minutes_rolled_past_59_carry_the_hour_and_its_pill_before_the_finger_lifts() {
    let rolled = TimeWheel {
        minute: 59,
        roll: Some(Roll {
            field: StepField::Minute,
            offset: ROW_PITCH,
        }),
        ..wheel(H12, 11)
    };
    assert_eq!(
        rows(&rolled.view(&Theme::default()), StepField::Hour),
        ["11", "12", "1"]
    );
    assert_eq!(lit_periods(rolled), (false, true));
}

#[test]
fn minutes_rolled_back_past_00_take_the_hour_back_across_midnight() {
    let rolled = TimeWheel {
        minute: 0,
        roll: Some(Roll {
            field: StepField::Minute,
            offset: -ROW_PITCH,
        }),
        ..wheel(Clock::H24, 0)
    };
    assert_eq!(
        rows(&rolled.view(&Theme::default()), StepField::Hour),
        ["22", "23", "00"]
    );
}

/// Whether the AM and the PM pill are lit.
fn lit_periods(wheel: TimeWheel<'_>) -> (bool, bool) {
    let theme = Theme::default();
    let node = wheel.view(&theme);
    let lit = |period| {
        let draws = draws_of(&node, &key(WheelPart::Period(period)))
            .expect("BUG: each pill answers to its key");
        fills(draws).contains(&theme.accent.primary_container)
    };
    (lit(Period::Am), lit(Period::Pm))
}

#[test]
fn every_part_answers_to_a_key_of_its_own_under_the_wheels() {
    let node = wheel(H12, 6).view(&Theme::default());
    let mut keys: Vec<String> = WheelPart::all(&H12).map(key).collect();
    assert!(keys.iter().all(|part| part.starts_with("wheel.")));
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 8, "two wheels, four arrows and two pills");
    let mut drawn = interaction_keys(&node);
    drawn.sort();
    assert_eq!(drawn, keys);
}

#[test]
fn an_hour_stepped_past_midnight_wraps_to_its_start() {
    assert_eq!(StepField::Hour.wrap(23, 1), 0);
}

#[test]
fn a_minute_stepped_below_zero_wraps_to_its_end() {
    assert_eq!(StepField::Minute.wrap(0, -1), 59);
}

#[test]
fn a_long_roll_wraps_more_than_once() {
    assert_eq!(StepField::Minute.wrap(30, 125), 35);
}

#[test]
fn an_hour_past_the_day_wraps_into_it_rather_than_panicking() {
    assert_eq!(StepField::Hour.wrap(300, -1), 11);
}

/// A 24 h wheel at `hour`:`minute`, nothing under the finger.
fn at(hour: u32, minute: u32) -> TimeWheel<'static> {
    TimeWheel {
        minute,
        ..wheel(Clock::H24, hour)
    }
}

fn arrow(field: StepField, step: Step) -> Arrow {
    Arrow { field, step }
}

fn once(field: StepField, step: Step) -> Tap {
    Tap::Once(WheelPart::Arrow(arrow(field, step)))
}

#[test]
fn a_lift_selects_the_time_the_band_shows_the_minutes_carried() {
    let rolled = TimeWheel {
        roll: Some(Roll {
            field: StepField::Minute,
            offset: ROW_PITCH,
        }),
        ..at(11, 59)
    };
    assert_eq!(rolled.selected(None), (12, 0));
}

#[test]
fn a_minute_arrow_carries_into_the_hour() {
    assert_eq!(
        at(11, 59).selected(Some(once(StepField::Minute, Step::Up))),
        (12, 0)
    );
}

#[test]
fn a_minute_arrow_past_midnight_wraps_the_day() {
    assert_eq!(
        at(23, 59).selected(Some(once(StepField::Minute, Step::Up))),
        (0, 0)
    );
    assert_eq!(
        at(0, 0).selected(Some(once(StepField::Minute, Step::Down))),
        (23, 59)
    );
}

#[test]
fn an_hour_arrow_leaves_the_minutes_alone() {
    assert_eq!(
        at(23, 30).selected(Some(once(StepField::Hour, Step::Up))),
        (0, 30)
    );
}

#[test]
fn hurried_minutes_go_to_the_next_five_that_way() {
    let fives = |step| Some(Tap::Fives(arrow(StepField::Minute, step)));
    assert_eq!(at(6, 32).selected(fives(Step::Up)), (6, 35));
    assert_eq!(at(6, 35).selected(fives(Step::Up)), (6, 40));
    assert_eq!(at(6, 32).selected(fives(Step::Down)), (6, 30));
    assert_eq!(at(6, 30).selected(fives(Step::Down)), (6, 25));
    assert_eq!(at(6, 57).selected(fives(Step::Up)), (7, 0));
}

#[test]
fn a_hurried_hour_still_steps_by_one() {
    let fives = Some(Tap::Fives(arrow(StepField::Hour, Step::Up)));
    assert_eq!(at(6, 32).selected(fives), (7, 32));
}

#[test]
fn a_period_pill_moves_the_hour_into_its_half_of_the_day() {
    let pill = |period| Some(Tap::Once(WheelPart::Period(period)));
    assert_eq!(at(9, 15).selected(pill(Period::Pm)), (21, 15));
    assert_eq!(at(9, 15).selected(pill(Period::Am)), (9, 15));
    assert_eq!(at(21, 15).selected(pill(Period::Am)), (9, 15));
}

#[test]
fn a_tap_on_a_wheel_itself_leaves_the_time() {
    let tap = Some(Tap::Once(WheelPart::Wheel(StepField::Hour)));
    assert_eq!(at(6, 30).selected(tap), (6, 30));
}

#[test]
fn half_a_row_passes_no_row_either_way() {
    let half = ROW_PITCH / 2.0;
    assert_eq!(
        (split_roll(half), split_roll(-half)),
        ((0, half), (0, -half))
    );
}

#[test]
fn past_half_a_row_the_roll_passes_it() {
    assert_eq!(
        split_roll(ROW_PITCH / 2.0 + 1.0),
        (1, 1.0 - ROW_PITCH / 2.0)
    );
}

#[test]
fn what_a_split_leaves_over_splits_into_no_row() {
    for offset in [
        -2.5 * ROW_PITCH,
        -0.5 * ROW_PITCH,
        0.7 * ROW_PITCH,
        1.5 * ROW_PITCH,
    ] {
        let (_, rest) = split_roll(offset);
        assert_eq!(split_roll(rest), (0, rest), "{offset}");
    }
}
