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

use bmc_ui::{ArcFill, Color, Draw, Node, SvgId, TextOverflow, interaction_keys};

use super::{Action, TileFeedback, ToggleTile};
use crate::Theme;
use crate::contrast::wcag_ratio;
use crate::icons::IconPair;
use crate::motion::{RippleSample, Shake};
use crate::state::{Availability, Toggle};
use crate::test_support::{canvases, mask_count, paragraphs, ripples_in};

const FILLED: SvgId = SvgId::from_wire(1).expect("BUG: 1 is a valid icon id");
const OUTLINE: SvgId = SvgId::from_wire(2).expect("BUG: 2 is a valid icon id");
const RIPPLE: RippleSample = RippleSample {
    x: 300.0,
    y: 20.0,
    radius: 120.0,
    opacity: 1.0,
};
/// Partway through the shake, while it swings and the reason is lit.
const SHAKEN_MS: u32 = 50;

fn tile(state: Toggle, availability: Availability, feedback: TileFeedback) -> ToggleTile<'static> {
    ToggleTile {
        icons: IconPair {
            on: Some(FILLED),
            off: Some(OUTLINE),
        },
        title: "LED",
        state,
        status: "Needs Wi-Fi",
        detail: None,
        action: Action::Tap,
        availability,
        feedback,
        key: "led",
        width: 400.0,
    }
}

fn shaken() -> TileFeedback {
    let mut shake = Shake::default();
    shake.advance(SHAKEN_MS);
    TileFeedback {
        shake: Some(shake),
        ..TileFeedback::default()
    }
}

fn icon(node: &Node) -> Option<SvgId> {
    canvases(node)
        .into_iter()
        .flat_map(|(_, draws)| draws)
        .find_map(|draw| {
            if let Draw::Svg { icon_id, .. } = draw {
                icon_id
            } else {
                None
            }
        })
}

fn status_color(tile: &ToggleTile<'_>) -> Color {
    let lines = paragraphs(&tile.view(&Theme::default()));
    lines.get(1).expect("BUG: a tile has a status line").0.color
}

fn shake_offset(node: &Node) -> f32 {
    let Node::Column(_, slot) = node else {
        panic!("a tile sits in a fixed slot");
    };
    let Some(Node::Row(props, _)) = slot.first() else {
        panic!("the slot holds the tile");
    };
    props.inset_left
}

#[test]
fn an_on_tile_shows_the_filled_icon() {
    let node =
        tile(Toggle::On, Availability::Enabled, TileFeedback::default()).view(&Theme::default());
    assert_eq!(icon(&node), Some(FILLED));
}

#[test]
fn an_off_tile_shows_the_outline_icon() {
    let node =
        tile(Toggle::Off, Availability::Enabled, TileFeedback::default()).view(&Theme::default());
    assert_eq!(icon(&node), Some(OUTLINE));
}

#[test]
fn a_pressed_tile_ripples_without_masking_its_corners() {
    let pressed = TileFeedback {
        ripple: Some(RIPPLE),
        ..TileFeedback::default()
    };
    let node = tile(Toggle::Off, Availability::Enabled, pressed).view(&Theme::default());
    assert_eq!(ripples_in(&node).len(), 1);
    assert_eq!(
        mask_count(&node),
        0,
        "the corners show whatever lies under the tile"
    );
}

#[test]
fn a_disabled_press_shakes_and_draws_no_ripple() {
    let pressed = TileFeedback {
        ripple: Some(RIPPLE),
        ..shaken()
    };
    let node = tile(Toggle::Off, Availability::Disabled, pressed).view(&Theme::default());
    assert!(ripples_in(&node).is_empty(), "no ripple");
    assert!(shake_offset(&node).abs() > 0.0, "the tile moves sideways");
}

#[test]
fn a_shake_lights_a_disabled_tiles_reason() {
    let at_rest = status_color(&tile(
        Toggle::Off,
        Availability::Disabled,
        TileFeedback::default(),
    ));
    let lit = status_color(&tile(Toggle::Off, Availability::Disabled, shaken()));
    assert!(
        lit.red() > at_rest.red(),
        "{lit:?} is no brighter than {at_rest:?}"
    );
}

#[test]
fn a_hold_tiles_hint_rests_dimmer_than_while_holding() {
    let hold = |ring| ToggleTile {
        action: Action::Hold { ring },
        ..tile(Toggle::Off, Availability::Enabled, TileFeedback::default())
    };
    let at_rest = status_color(&hold(None));
    let holding = status_color(&hold(Some(0.5)));
    assert!(
        holding.red() > at_rest.red(),
        "{holding:?} is no brighter than {at_rest:?}"
    );
}

#[test]
fn a_hold_tiles_hint_on_an_on_tile_dims_into_the_accent_not_the_surface() {
    let resting = ToggleTile {
        action: Action::Hold { ring: None },
        ..tile(Toggle::On, Availability::Enabled, TileFeedback::default())
    };
    let ratio = wcag_ratio(
        status_color(&resting),
        Theme::default().accent.primary_container,
    );
    assert!(
        ratio >= 3.0,
        "the resting hint reads {ratio:.2}:1 on the accent"
    );
}

#[test]
fn a_long_title_ends_in_an_ellipsis_rather_than_wrapping() {
    let node =
        tile(Toggle::Off, Availability::Enabled, TileFeedback::default()).view(&Theme::default());
    let (title, _) = paragraphs(&node)
        .into_iter()
        .next()
        .expect("BUG: a tile has a title");
    assert_eq!(title.text_overflow, TextOverflow::Ellipsis);
}

#[test]
fn the_whole_tile_answers_to_its_key() {
    let node =
        tile(Toggle::Off, Availability::Enabled, TileFeedback::default()).view(&Theme::default());
    assert_eq!(interaction_keys(&node), ["led"]);
}

fn ring_colour(state: Toggle) -> Color {
    let held = ToggleTile {
        action: Action::Hold { ring: Some(0.5) },
        ..tile(state, Availability::Enabled, TileFeedback::default())
    };
    canvases(&held.view(&Theme::default()))
        .into_iter()
        .flat_map(|(_, draws)| draws)
        .find_map(|draw| {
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
        .expect("BUG: a held tile draws its ring")
}

#[test]
fn an_on_tiles_hold_ring_shows_on_the_accent_fill() {
    let accent = Theme::default().accent;
    assert_eq!(ring_colour(Toggle::On), accent.on_primary_container);
    assert_eq!(ring_colour(Toggle::Off), accent.primary_container);
}

#[test]
fn a_disabled_hold_tile_draws_no_ring() {
    let held = ToggleTile {
        action: Action::Hold { ring: Some(0.5) },
        ..tile(Toggle::Off, Availability::Disabled, TileFeedback::default())
    };
    let rings = canvases(&held.view(&Theme::default()))
        .into_iter()
        .flat_map(|(_, draws)| draws)
        .filter(|draw| matches!(draw, Draw::Arc { .. }))
        .count();
    assert_eq!(rings, 0);
}

#[test]
fn a_disabled_tile_fades_its_fill_towards_the_surface() {
    let theme = Theme::default();
    let fill = |availability| {
        canvases(&tile(Toggle::Off, availability, TileFeedback::default()).view(&theme))
            .into_iter()
            .flat_map(|(_, draws)| draws)
            .find_map(|draw| {
                if let Draw::Rect {
                    fill: bmc_ui::Fill::Solid(color),
                    ..
                } = draw
                {
                    Some(color)
                } else {
                    None
                }
            })
            .expect("BUG: a tile draws its body")
    };
    let off = theme.scheme.surface_container_highest;
    assert_eq!(fill(Availability::Enabled), off);
    assert_eq!(fill(Availability::Disabled), theme.scheme.disabled(off));
}
