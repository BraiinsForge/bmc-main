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

use std::time::Duration;

use bmc_ui::{
    ArcFill, Color, Draw, FontWeight, Node, SvgId, TextOverflow, TextStyle, interaction_keys,
};

use super::HoldRow;
use crate::Theme;
use crate::contrast::wcag_ratio;
use crate::list::RowSize;
use crate::motion::{HoldSample, RippleSample, Shake};
use crate::state::Availability;
use crate::test_support::{canvases, paragraphs, ripples_in};
use crate::toggle_tile::{Status, TileFeedback};

const ICON: SvgId = SvgId::from_wire(1).expect("BUG: 1 is a valid icon id");
const RIPPLE: RippleSample = RippleSample {
    x: 300.0,
    y: 20.0,
    radius: 120.0,
    opacity: 1.0,
};
/// Partway through the shake, while it swings and the hint is lit.
const SHAKEN: Duration = Duration::from_millis(50);
const HELD: HoldSample = HoldSample { ring: Some(0.5) };

fn hold_row(
    status: Status<'static>,
    availability: Availability,
    feedback: TileFeedback,
) -> HoldRow<'static> {
    HoldRow {
        icon: Some(ICON),
        title: "Restart",
        status,
        availability,
        feedback,
        key: "restart",
        width: 600.0,
    }
}

fn at_rest() -> HoldRow<'static> {
    hold_row(
        Status::Hint("Hold 5 s to restart the Deck"),
        Availability::Enabled,
        TileFeedback::default(),
    )
}

fn shaken() -> TileFeedback {
    TileFeedback {
        shake: Some(Shake::new(Duration::ZERO).sample(SHAKEN)),
        ..TileFeedback::default()
    }
}

fn status_style(row: &HoldRow<'_>) -> TextStyle {
    paragraphs(&row.view(&Theme::default()))
        .get(1)
        .expect("BUG: a hold row has a status line")
        .0
}

fn shake_offset(node: &Node) -> f32 {
    let Node::Column(_, slot) = node else {
        panic!("a row sits in a fixed slot");
    };
    let Some(Node::Row(props, _)) = slot.first() else {
        panic!("the slot holds the row");
    };
    props.inset_left
}

fn rings(node: &Node) -> Vec<Color> {
    canvases(node)
        .into_iter()
        .flat_map(|(_, draws)| draws)
        .filter_map(|draw| {
            if let Draw::Arc {
                fill: ArcFill::Solid(color),
                ..
            } = draw
            {
                Some(color)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn a_hold_row_stands_as_tall_as_a_tall_list_row() {
    let node = at_rest().view(&Theme::default());
    let Node::Column(props, _) = node else {
        panic!("a row sits in a fixed slot");
    };
    assert_eq!(props.height, RowSize::Tall.height());
}

#[test]
fn a_hint_rests_dimmer_than_a_plain_status() {
    let hint = status_style(&at_rest());
    let countdown = status_style(&hold_row(
        Status::Plain("Restarting in 3 s · release to cancel"),
        Availability::Enabled,
        TileFeedback {
            hold: Some(HELD),
            ..TileFeedback::default()
        },
    ));
    assert!(
        countdown.color.red() > hint.color.red(),
        "{:?} is no brighter than {:?}",
        countdown.color,
        hint.color
    );
}

#[test]
fn a_plain_status_reads_bold() {
    let failed = status_style(&hold_row(
        Status::Plain("Couldn't restart"),
        Availability::Enabled,
        TileFeedback::default(),
    ));
    assert_eq!(failed.weight, FontWeight::BOLD);
}

#[test]
fn a_resting_hint_is_not_bold() {
    assert_ne!(status_style(&at_rest()).weight, FontWeight::BOLD);
}

#[test]
fn a_shake_lights_the_hint_brighter_and_bold() {
    let resting = status_style(&at_rest());
    let lit = status_style(&HoldRow {
        feedback: shaken(),
        ..at_rest()
    });
    assert!(
        lit.color.red() > resting.color.red(),
        "{:?} is no brighter than {:?}",
        lit.color,
        resting.color
    );
    assert_eq!(lit.weight, FontWeight::BOLD);
}

#[test]
fn a_resting_hint_keeps_aa_on_the_row() {
    let theme = Theme::default();
    let ratio = wcag_ratio(
        status_style(&at_rest()).color,
        theme.scheme.surface_container_low,
    );
    assert!(ratio >= 4.5, "the resting hint reads {ratio:.2}:1");
}

#[test]
fn a_held_row_rings_its_disc_in_the_accent() {
    let held = HoldRow {
        feedback: TileFeedback {
            hold: Some(HELD),
            ..TileFeedback::default()
        },
        ..at_rest()
    };
    assert_eq!(
        rings(&held.view(&Theme::default())),
        [Theme::default().accent.primary_container]
    );
}

#[test]
fn a_disabled_row_shakes_without_a_ripple_or_a_ring() {
    let pressed = hold_row(
        Status::Hint("Not available on this Deck"),
        Availability::Disabled,
        TileFeedback {
            ripple: Some(RIPPLE),
            hold: Some(HELD),
            ..shaken()
        },
    );
    let node = pressed.view(&Theme::default());
    assert!(ripples_in(&node).is_empty(), "no ripple");
    assert!(rings(&node).is_empty(), "no ring");
    assert!(shake_offset(&node).abs() > 0.0, "the row moves sideways");
}

#[test]
fn a_long_title_ends_in_an_ellipsis_rather_than_wrapping() {
    let (title, _) = paragraphs(&at_rest().view(&Theme::default()))
        .into_iter()
        .next()
        .expect("BUG: a hold row has a title");
    assert_eq!(title.text_overflow, TextOverflow::Ellipsis);
}

#[test]
fn the_whole_row_answers_to_its_key() {
    assert_eq!(
        interaction_keys(&at_rest().view(&Theme::default())),
        ["restart"]
    );
}
