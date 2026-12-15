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

use std::time::Duration;

use bmc_ui::{ArcFill, Color, Draw, Node, SvgId, TextOverflow, interaction_keys};

use super::{Status, TileFeedback, ToggleTile};
use crate::Theme;
use crate::contrast::wcag_ratio;
use crate::icons::IconPair;
use crate::motion::{HoldSample, RippleSample, Shake};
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
const SHAKEN: Duration = Duration::from_millis(50);

fn tile(state: Toggle, availability: Availability, feedback: TileFeedback) -> ToggleTile<'static> {
    ToggleTile {
        icons: IconPair {
            on: Some(FILLED),
            off: Some(OUTLINE),
        },
        title: "LED",
        state,
        status: Status::Plain("Needs Wi-Fi"),
        detail: None,
        availability,
        feedback,
        key: "led",
        width: 400.0,
    }
}

fn shaken() -> TileFeedback {
    TileFeedback {
        shake: Some(Shake::new(Duration::ZERO).sample(SHAKEN)),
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

/// A hold tile in `state` at rest, its status a hint.
fn hinted(state: Toggle, feedback: TileFeedback) -> ToggleTile<'static> {
    ToggleTile {
        status: Status::Hint("Hold 2 s to restart"),
        ..tile(state, Availability::Enabled, feedback)
    }
}

/// A hold tile in `state` saying `words` plainly, as it does while held and once it has acted.
fn plain(state: Toggle, words: &'static str, hold: Option<HoldSample>) -> ToggleTile<'static> {
    ToggleTile {
        status: Status::Plain(words),
        ..tile(
            state,
            Availability::Enabled,
            TileFeedback {
                hold,
                ..TileFeedback::default()
            },
        )
    }
}

#[test]
fn a_hint_rests_dimmer_than_a_plain_status() {
    let hint = status_color(&hinted(Toggle::Off, TileFeedback::default()));
    let countdown = status_color(&plain(
        Toggle::Off,
        "Restart in 1.0 s",
        Some(HoldSample { ring: Some(0.5) }),
    ));
    assert!(
        countdown.red() > hint.red(),
        "{countdown:?} is no brighter than {hint:?}"
    );
}

#[test]
fn a_plain_status_stays_at_full_strength_once_the_hold_has_settled() {
    let settled = status_color(&plain(Toggle::Off, "Restarting…", None));
    let holding = status_color(&plain(
        Toggle::Off,
        "Restarting…",
        Some(HoldSample { ring: Some(1.0) }),
    ));
    assert_eq!(settled, holding);
}

#[test]
fn a_shake_lights_a_hint() {
    let at_rest = status_color(&hinted(Toggle::Off, TileFeedback::default()));
    let lit = status_color(&hinted(Toggle::Off, shaken()));
    assert!(
        lit.red() > at_rest.red(),
        "{lit:?} is no brighter than {at_rest:?}"
    );
}

#[test]
fn a_disabled_tile_dims_a_hint_as_it_dims_its_reason() {
    let reason = status_color(&tile(
        Toggle::Off,
        Availability::Disabled,
        TileFeedback::default(),
    ));
    let hint = status_color(&ToggleTile {
        availability: Availability::Disabled,
        ..hinted(Toggle::Off, TileFeedback::default())
    });
    assert_eq!(hint, reason);
}

#[test]
fn a_hold_tiles_resting_hint_keeps_aa_on_the_accent_and_on_grey() {
    let theme = Theme::default();
    for (state, fill) in [
        (Toggle::On, theme.accent.primary_container),
        (Toggle::Off, theme.scheme.surface_container_highest),
    ] {
        let ratio = wcag_ratio(status_color(&hinted(state, TileFeedback::default())), fill);
        assert!(
            ratio >= 4.5,
            "the {state:?} tile's resting hint reads {ratio:.2}:1"
        );
    }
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
    let held = plain(
        state,
        "Restart in 1.0 s",
        Some(HoldSample { ring: Some(0.5) }),
    );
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
        availability: Availability::Disabled,
        ..plain(
            Toggle::Off,
            "Restart in 1.0 s",
            Some(HoldSample { ring: Some(0.5) }),
        )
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
