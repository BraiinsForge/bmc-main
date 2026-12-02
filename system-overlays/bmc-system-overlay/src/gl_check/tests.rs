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

//! Trees whose static half changes in part from one frame to the next,
//! each frame checked against a full paint.

use bmc_render::tree::{Draw, Node, StaticLayer};
use bmc_render::ui::{
    AnimProperty, ButtonSize, ButtonStyle, Color, Easing, LoopMode, PropsData, TextStyle, canvas,
    col, make_button, row, text,
};

use super::{CAPTURED, PATCHED, REUSED, assert_layered_run_matches_full_paint, paint_node};
use crate::{FrameKind, TreeUi};

const SIZE: (u32, u32) = (480, 320);

/// Replays painted after each fresh frame, so the damage of a patch reaches both buffers.
const REPLAYS: usize = 2;

const PANEL: Color = Color::from_rgb(30, 34, 40);
const INK: Color = Color::from_rgb(235, 235, 240);

/// A label set tighter than its font, so its glyphs reach past its box.
fn label(content: &str) -> Node {
    text(
        content,
        TextStyle {
            size: 26,
            line_height: 0.8,
            color: INK,
            ..TextStyle::default()
        },
    )
}

/// A rounded panel of a fixed size over a translucent scrim, as the tray draws its pages,
/// holding `children`.
fn page(children: Vec<Node>) -> Node {
    col(
        PropsData {
            background: Color::from_rgba(0, 0, 0, 120),
            padding: 16.0,
            ..PropsData::default()
        },
        [col(
            PropsData {
                height: 260.0,
                background: PANEL,
                border_radius: 18.0,
                padding: 12.0,
                gap: 10.0,
                ..PropsData::default()
            },
            children,
        )],
    )
}

/// A static slider: a track and a thumb at `value` percent, with its value printed beside it.
fn slider(value: u8) -> Node {
    let x = 10.0 + 2.8 * f32::from(value);
    row(
        PropsData {
            gap: 12.0,
            ..PropsData::default()
        },
        [
            canvas(
                PropsData {
                    width: 300.0,
                    height: 40.0,
                    ..PropsData::default()
                },
                [
                    Draw::rect(10.0, 17.0, 280.0, 6.0, Color::from_rgb(90, 90, 100)),
                    Draw::rect(10.0, 17.0, x - 10.0, 6.0, Color::from_rgb(80, 160, 255)),
                    Draw::circle(x, 20.0, 13.5, INK),
                ],
            ),
            label(&format!("{value}%")),
        ],
    )
}

fn tile(color: Color) -> Node {
    col(
        PropsData {
            width: 90.0,
            height: 60.0,
            background: color,
            border_radius: 10.0,
            ..PropsData::default()
        },
        [],
    )
}

/// A shadowed badge, whose blur reaches to the edge of its canvas.
fn shadowed_badge() -> Node {
    canvas(
        PropsData {
            width: 80.0,
            height: 50.0,
            ..PropsData::default()
        },
        [Draw::Shadow {
            dx: 6.0,
            dy: 6.0,
            blur: 8.0,
            color: Color::from_rgba(0, 0, 0, 220),
            inner: Box::new(Draw::rect(
                8.0,
                8.0,
                56.0,
                28.0,
                Color::from_rgb(220, 70, 60),
            )),
        }],
    )
}

fn spinner() -> Node {
    canvas(
        PropsData {
            width: 40.0,
            height: 40.0,
            ..PropsData::default()
        },
        [Draw::rect(12.0, 4.0, 16.0, 32.0, INK).animate(
            AnimProperty::Rotate,
            0.0,
            360.0,
            900,
            Easing::Linear,
            LoopMode::Forever,
        )],
    )
}

/// Paint each tree fresh, then [`REPLAYS`] replays of it,
/// and return what each fresh frame did with the layer.
fn fresh_frames(trees: &[Node]) -> Option<Vec<StaticLayer>> {
    let outcomes = assert_layered_run_matches_full_paint(SIZE, |run| {
        let mut tree = TreeUi::new(run.now());
        for node in trees {
            paint_node(run, &mut tree, node, FrameKind::Fresh);
            for _ in 0..REPLAYS {
                paint_node(run, &mut tree, node, FrameKind::AnimationOnly);
            }
        }
    })?;
    Some(outcomes.into_iter().step_by(REPLAYS + 1).collect())
}

fn assert_fresh_frames(trees: &[Node], expected: &[StaticLayer]) {
    if let Some(outcomes) = fresh_frames(trees) {
        assert_eq!(outcomes, expected);
    }
}

#[test]
fn a_slider_drag_patches_the_layer() {
    let trees: Vec<Node> = [10, 30, 50, 70, 90]
        .into_iter()
        .map(|value| {
            page(vec![
                label("Brightness"),
                slider(value),
                label("Night mode"),
            ])
        })
        .collect();
    assert_fresh_frames(&trees, &[CAPTURED, PATCHED, PATCHED, PATCHED, PATCHED]);
}

#[test]
fn a_stepper_count_patches_the_layer() {
    let stepper = |count: u8| {
        page(vec![row(
            PropsData {
                gap: 8.0,
                ..PropsData::default()
            },
            [
                make_button(
                    "minus",
                    "-",
                    ButtonStyle::Secondary,
                    ButtonSize::Normal,
                    None,
                    false,
                    None,
                ),
                label(&format!("{count}× Ýgj")),
                make_button(
                    "plus",
                    "+",
                    ButtonStyle::Secondary,
                    ButtonSize::Normal,
                    None,
                    false,
                    None,
                ),
            ],
        )])
    };
    assert_fresh_frames(
        &[stepper(1), stepper(2), stepper(3), stepper(12)],
        &[CAPTURED, PATCHED, PATCHED, PATCHED],
    );
}

#[test]
fn a_tile_colour_patches_the_layer() {
    let grid = |confirmed: bool| {
        let middle = if confirmed {
            Color::from_rgb(40, 180, 90)
        } else {
            Color::from_rgb(70, 70, 80)
        };
        page(vec![row(
            PropsData {
                gap: 10.0,
                ..PropsData::default()
            },
            [
                tile(Color::from_rgb(70, 70, 80)),
                tile(middle),
                tile(Color::from_rgb(70, 70, 80)),
            ],
        )])
    };
    assert_fresh_frames(
        &[grid(false), grid(true), grid(false)],
        &[CAPTURED, PATCHED, PATCHED],
    );
}

#[test]
fn a_wider_label_shifts_its_siblings_and_patches_them_too() {
    let line = |count: &str| {
        page(vec![row(
            PropsData {
                gap: 10.0,
                ..PropsData::default()
            },
            [
                label(count),
                label("portions"),
                tile(Color::from_rgb(200, 120, 40)),
            ],
        )])
    };
    assert_fresh_frames(
        &[line("1 Ýg"), line("1000 Ýg"), line("7 Ýg")],
        &[CAPTURED, PATCHED, PATCHED],
    );
}

#[test]
fn an_inserted_row_patches_its_parent() {
    let list = |rows: &[&str]| {
        page(vec![
            label("Header"),
            col(
                PropsData {
                    gap: 4.0,
                    ..PropsData::default()
                },
                rows.iter().map(|row| label(row)).collect::<Vec<_>>(),
            ),
            label("Footer"),
        ])
    };
    assert_fresh_frames(
        &[
            list(&["one", "two"]),
            list(&["one", "new", "two"]),
            list(&["one", "two"]),
        ],
        &[CAPTURED, PATCHED, PATCHED],
    );
}

#[test]
fn a_change_beside_a_shadow_repaints_the_shadow_it_overlaps() {
    let near = |value: &str| {
        page(vec![row(
            PropsData {
                gap: 0.0,
                ..PropsData::default()
            },
            [shadowed_badge(), label(value)],
        )])
    };
    assert_fresh_frames(
        &[near("10 °C Ýg"), near("11 °C Ýg"), near("9 °C Ýg")],
        &[CAPTURED, PATCHED, PATCHED],
    );
}

#[test]
fn a_change_beside_an_animation_patches_around_it() {
    let busy = |value: u8| page(vec![row(PropsData::default(), [spinner(), slider(value)])]);
    assert_fresh_frames(
        &[busy(20), busy(40), busy(60)],
        &[CAPTURED, PATCHED, PATCHED],
    );
}

#[test]
fn a_page_change_captures_the_layer_whole() {
    let first = page(vec![label("Device"), slider(40)]);
    let second = page(vec![
        tile(Color::from_rgb(200, 40, 40)),
        label("Network"),
        label("Wi-Fi"),
        label("Address"),
    ]);
    assert_fresh_frames(&[first, second], &[CAPTURED, CAPTURED]);
}

#[test]
fn an_unchanged_fresh_tree_reuses_the_layer() {
    let tree = page(vec![label("Device"), slider(40)]);
    assert_fresh_frames(&[tree.clone(), tree], &[CAPTURED, REUSED]);
}
