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

use super::{ICON_SIZE, ListGroup, ListRow, RowForm, RowSize, Trailing};
use crate::Theme;
use crate::contrast::wcag_ratio;
use crate::motion::RippleSample;
use crate::shape::{RADIUS_LARGE, RADIUS_SMALL};
use crate::spacing::ROW_GAP;
use crate::state::{Availability, Toggle};
use crate::test_support::{canvases, mask_count, paragraphs, ripples_in};

const WIDTH: f32 = 600.0;

fn list_row(key: &'static str) -> ListRow<'static> {
    ListRow {
        icon: None,
        title: "Wi-Fi",
        supporting: None,
        size: RowSize::Compact,
        trailing: Trailing::None,
        availability: Availability::Enabled,
        ripple: None,
        key,
        form: RowForm::Content,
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

/// The row's lines of text, top to bottom, as the paragraphs read.
fn words(list_row: ListRow<'static>) -> Vec<(bmc_ui::TextStyle, String)> {
    paragraphs(&group(vec![list_row]))
        .into_iter()
        .map(|(style, spans)| (style, spans.into_iter().map(|span| span.text).collect()))
        .collect()
}

#[test]
fn a_supporting_line_reads_under_the_title() {
    let lines = words(ListRow {
        supporting: Some("Not available on this Deck"),
        ..list_row("wifi")
    });
    let texts: Vec<&str> = lines.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts, ["Wi-Fi", "Not available on this Deck"]);
}

#[test]
fn a_supporting_line_is_quieter_than_the_title() {
    let lines = words(ListRow {
        supporting: Some("Not available on this Deck"),
        ..list_row("wifi")
    });
    let [(title, _), (supporting, _)] = lines.as_slice() else {
        panic!("BUG: a title and a supporting line, got {lines:?}");
    };
    assert!(
        supporting.size < title.size && supporting.color != title.color,
        "smaller and dimmer: {supporting:?} under {title:?}"
    );
}

#[test]
fn a_disabled_row_fades_its_supporting_line_too() {
    let theme = Theme::default();
    let lines = words(ListRow {
        supporting: Some("Not available on this Deck"),
        availability: Availability::Disabled,
        ..list_row("wifi")
    });
    assert_eq!(
        lines[1].0.color,
        theme.scheme.disabled(theme.scheme.on_surface_variant)
    );
}

#[test]
fn a_row_and_its_switch_answer_to_their_own_keys() {
    let with_switch = ListRow {
        trailing: Trailing::Switch {
            state: Toggle::On,
            key: "alarm-1-switch",
        },
        ..list_row("alarm-1")
    };
    assert_eq!(
        interaction_keys(&group(vec![with_switch])),
        ["alarm-1", "alarm-1-switch"]
    );
}

fn skeleton(size: RowSize) -> ListRow<'static> {
    ListRow {
        size,
        trailing: Trailing::Switch {
            state: Toggle::On,
            key: "alarm-1-switch",
        },
        form: RowForm::Skeleton,
        ..list_row("alarm-1")
    }
}

/// How many draws of the tree lie in the bars' colour.
fn bar_draws(node: &Node) -> usize {
    let bar = Theme::default().scheme.surface_container_highest;
    canvases(node)
        .iter()
        .flat_map(|(_, draws)| draws)
        .filter(|draw| {
            matches!(draw,
                Draw::Rect { fill: Fill::Solid(color), .. } | Draw::Circle { fill: Fill::Solid(color), .. }
                    if *color == bar)
        })
        .count()
}

#[test]
fn a_skeleton_row_answers_no_touch() {
    assert!(interaction_keys(&group(vec![skeleton(RowSize::Compact)])).is_empty());
}

#[test]
fn a_skeleton_row_shows_no_words() {
    assert!(paragraphs(&group(vec![skeleton(RowSize::Tall)])).is_empty());
}

#[test]
fn a_skeleton_row_keeps_its_height() {
    let node = group(vec![skeleton(RowSize::Tall)]);
    let (props, _) = canvases(&node)
        .into_iter()
        .next()
        .expect("BUG: a skeleton row is one canvas");
    assert!((props.height - RowSize::Tall.height()).abs() < f32::EPSILON);
}

#[test]
fn a_skeletons_bars_stand_out_from_its_row_as_the_qr_skeleton_does() {
    let row = Theme::default().scheme.surface_container_low;
    let bars: Vec<Color> = canvases(&group(vec![skeleton(RowSize::Tall)]))
        .iter()
        .flat_map(|(_, draws)| draws)
        .filter_map(|draw| {
            let (Draw::Rect {
                fill: Fill::Solid(color),
                ..
            }
            | Draw::Circle {
                fill: Fill::Solid(color),
                ..
            }) = draw
            else {
                return None;
            };
            Some(*color)
        })
        .filter(|color| *color != row)
        .collect();
    assert!(!bars.is_empty(), "a skeleton draws its bars");
    for bar in bars {
        let ratio = wcag_ratio(bar, row);
        assert!(
            ratio >= 1.5,
            "a bar at {ratio:.2}:1 fades into its row from a metre away"
        );
    }
}

#[test]
fn a_tall_skeleton_draws_the_bars_a_compact_one_does() {
    assert_eq!(
        bar_draws(&group(vec![skeleton(RowSize::Tall)])),
        bar_draws(&group(vec![skeleton(RowSize::Compact)])),
        "one bar for the title, and none under it"
    );
}

fn skeleton_ending(trailing: Trailing<'static>) -> Node {
    group(vec![ListRow {
        trailing,
        form: RowForm::Skeleton,
        ..list_row("info")
    }])
}

/// Where the bar at the row's right end starts.
fn trailing_bar_left(node: &Node) -> f32 {
    let bar = Fill::Solid(Theme::default().scheme.surface_container_highest);
    canvases(node)
        .iter()
        .flat_map(|(_, draws)| draws)
        .filter_map(|draw| {
            if let Draw::Rect { x, fill, .. } = draw
                && *fill == bar
            {
                Some(*x)
            } else if let Draw::Circle { cx, r, fill, .. } = draw
                && *fill == bar
            {
                Some(cx - r)
            } else {
                None
            }
        })
        .filter(|left| *left > WIDTH / 2.0)
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn a_skeleton_keeps_no_room_for_a_chevron_a_value_row_has_not() {
    let value = trailing_bar_left(&skeleton_ending(Trailing::Value("192.168.1.42")));
    let navigate = trailing_bar_left(&skeleton_ending(Trailing::Navigate {
        value: Some("English"),
        chevron: None,
    }));
    assert!(value > navigate);
}

#[test]
fn a_value_row_ends_at_its_value() {
    let node = group(vec![ListRow {
        trailing: Trailing::Value("192.168.1.42"),
        ..list_row("ip")
    }]);
    let Node::Row(_, children) = &rows(&node)[0] else {
        panic!("a list row is a row");
    };
    assert!(
        matches!(
            children.iter().rev().nth(1),
            Some(Node::Column(_, value)) if matches!(value.as_slice(), [Node::Paragraph { .. }])
        ),
        "the value meets the end padding, with no chevron or gap after it"
    );
}

/// The `flex` of the row's text columns in order: the words', then the value's if it shows one.
fn text_flexes(list_row: ListRow<'static>) -> Vec<f32> {
    let node = group(vec![list_row]);
    let Node::Row(_, children) = &rows(&node)[0] else {
        panic!("a list row is a row");
    };
    children
        .iter()
        .filter_map(|child| {
            let Node::Column(props, inner) = child else {
                return None;
            };
            let holds_text = inner
                .iter()
                .any(|node| matches!(node, Node::Paragraph { .. }));
            holds_text.then_some(props.flex)
        })
        .collect()
}

#[test]
fn beside_a_value_the_title_keeps_its_width_and_the_value_takes_the_rest() {
    let flexes = text_flexes(ListRow {
        trailing: Trailing::Value("A network name long enough to fill the row"),
        ..list_row("wifi")
    });
    assert_eq!(flexes, [0.0, 1.0]);
}

#[test]
fn without_a_value_the_title_takes_the_row() {
    let flexes = text_flexes(ListRow {
        trailing: Trailing::Switch {
            state: Toggle::On,
            key: "wifi-switch",
        },
        ..list_row("wifi")
    });
    assert_eq!(flexes, [1.0]);
}

#[test]
fn a_navigating_row_keeps_its_chevrons_room_before_the_icon_registers() {
    let node = group(vec![ListRow {
        trailing: Trailing::Navigate {
            value: None,
            chevron: None,
        },
        ..list_row("language")
    }]);
    let (slot, _) = canvases(&rows(&node)[0])
        .into_iter()
        .rev()
        .nth(1)
        .expect("BUG: a navigating row ends in its chevron's slot and the end padding");
    assert!(
        (slot.width - ICON_SIZE).abs() < f32::EPSILON
            && (slot.height - ICON_SIZE).abs() < f32::EPSILON,
        "the chevron's square slot, drawn empty"
    );
}

#[test]
fn a_row_stands_as_tall_as_its_size() {
    for size in [RowSize::Compact, RowSize::Tall] {
        let node = group(vec![ListRow {
            size,
            ..list_row("alarm")
        }]);
        let [Node::Row(props, _)] = rows(&node) else {
            panic!("a group of one row");
        };
        assert!(
            (props.height - size.height()).abs() < f32::EPSILON,
            "{size:?}"
        );
    }
}

#[test]
fn a_supporting_line_makes_a_compact_row_tall() {
    let list_row = ListRow {
        supporting: Some("Not available on this Deck"),
        ..list_row("supporting")
    };
    let node = group(vec![list_row]);
    let [Node::Row(props, _)] = rows(&node) else {
        panic!("a group of one row");
    };
    assert!((props.height - RowSize::Tall.height()).abs() < f32::EPSILON);
}

#[test]
fn a_disabled_row_disables_its_switch() {
    let theme = Theme::default();
    let lit = |availability| {
        let node = group(vec![ListRow {
            availability,
            trailing: Trailing::Switch {
                state: Toggle::On,
                key: "led-switch",
            },
            ..list_row("led")
        }]);
        let accent = Fill::Solid(theme.accent.primary_container);
        canvases(&node)
            .iter()
            .flat_map(|(_, draws)| draws)
            .any(|draw| {
                matches!(draw,
                Draw::Rect { fill, .. } | Draw::Circle { fill, .. } if *fill == accent)
            })
    };
    assert!(lit(Availability::Enabled), "an on switch shows the accent");
    assert!(
        !lit(Availability::Disabled),
        "a disabled row's switch does not"
    );
}
