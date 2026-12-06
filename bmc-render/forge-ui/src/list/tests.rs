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

use bmc_ui::{Draw, Node, interaction_keys};

use super::{ListGroup, ListRow, Trailing};
use crate::motion::RippleSample;
use crate::shape::{RADIUS_LARGE, RADIUS_SMALL};
use crate::spacing::ROW_GAP;
use crate::state::{Availability, Toggle};
use crate::test_support::{canvases, mask_count, paragraphs, ripples_in};
use crate::{Switch, Theme};

const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 64.0;

fn list_row(key: &'static str) -> ListRow<'static> {
    ListRow {
        icon: None,
        title: "Wi-Fi",
        supporting: None,
        trailing: Trailing::None,
        availability: Availability::Enabled,
        ripple: None,
        key,
        height: HEIGHT,
    }
}

fn group(rows: Vec<ListRow<'static>>) -> Node {
    ListGroup { rows, width: WIDTH }.view(&Theme::default())
}

fn rows(node: &Node) -> &[Node] {
    let Node::Column(_, rows) = node else {
        panic!("a group is a column of rows");
    };
    rows
}

/// The radius of a row body's top-left and bottom-left corner discs.
fn corner_radii(list_row: &Node) -> (f32, f32) {
    let (_, body) = canvases(list_row)
        .into_iter()
        .next()
        .expect("BUG: a row draws its body first");
    let discs: Vec<f32> = body
        .into_iter()
        .filter_map(|draw| {
            if let Draw::Circle { cx, r, .. } = draw
                && (cx - r).abs() < f32::EPSILON
            {
                Some(r)
            } else {
                None
            }
        })
        .collect();
    let [top, bottom] = discs[..] else {
        panic!("a row has one left disc at the top and one at the bottom, got {discs:?}");
    };
    (top, bottom)
}

#[test]
fn a_lone_row_is_rounded_large_all_round() {
    let node = group(vec![list_row("a")]);
    assert_eq!(corner_radii(&rows(&node)[0]), (RADIUS_LARGE, RADIUS_LARGE));
}

#[test]
fn rows_round_large_at_the_group_ends_and_small_where_they_meet() {
    let node = group(vec![list_row("a"), list_row("b"), list_row("c")]);
    let radii: Vec<(f32, f32)> = rows(&node).iter().map(corner_radii).collect();
    assert_eq!(
        radii,
        [
            (RADIUS_LARGE, RADIUS_SMALL),
            (RADIUS_SMALL, RADIUS_SMALL),
            (RADIUS_SMALL, RADIUS_LARGE),
        ]
    );
}

#[test]
fn rows_sit_a_row_gap_apart() {
    let node = group(vec![list_row("a"), list_row("b")]);
    let Node::Column(props, _) = node else {
        panic!("a group is a column of rows");
    };
    assert_eq!(props.gap, ROW_GAP);
}

#[test]
fn a_pressed_row_ripples_without_masking_its_corners() {
    let pressed = ListRow {
        ripple: Some(RippleSample {
            x: 500.0,
            y: 10.0,
            radius: 200.0,
            opacity: 1.0,
        }),
        ..list_row("a")
    };
    let node = group(vec![pressed]);
    assert_eq!(ripples_in(&node).len(), 1);
    assert_eq!(
        mask_count(&node),
        0,
        "the corners show whatever lies under the group"
    );
}

#[test]
fn a_disabled_row_never_ripples() {
    let pressed = ListRow {
        availability: Availability::Disabled,
        ripple: Some(RippleSample {
            x: 500.0,
            y: 10.0,
            radius: 200.0,
            opacity: 1.0,
        }),
        ..list_row("a")
    };
    assert!(ripples_in(&group(vec![pressed])).is_empty());
}

#[test]
fn a_disabled_row_fades_its_title_towards_the_surface() {
    let theme = Theme::default();
    let title = |availability| {
        let node = group(vec![ListRow {
            availability,
            ..list_row("wifi")
        }]);
        let (style, _) = paragraphs(&node)
            .into_iter()
            .next()
            .expect("BUG: a row has a title");
        style.color
    };
    assert_eq!(title(Availability::Enabled), theme.scheme.on_surface);
    assert_eq!(
        title(Availability::Disabled),
        theme.scheme.disabled(theme.scheme.on_surface)
    );
}

#[test]
fn a_row_and_its_switch_answer_to_their_own_keys() {
    let with_switch = ListRow {
        trailing: Trailing::Switch(Switch {
            state: Toggle::On,
            availability: Availability::Enabled,
            key: "alarm-1-switch",
        }),
        ..list_row("alarm-1")
    };
    assert_eq!(
        interaction_keys(&group(vec![with_switch])),
        ["alarm-1", "alarm-1-switch"]
    );
}
