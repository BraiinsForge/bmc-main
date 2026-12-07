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
    AnimProperty, ButtonSize, ButtonStyle, Color, Easing, FontFamily, ICON_INFO, LoopMode,
    NotificationKind, PropsData, SwitcherTab, TagIcon, TagKind, TextStyle, canvas, col,
    make_button, modal, notification, row, scroll, switcher_with_ids, tag, text,
};

use super::{
    CAPTURED, PATCHED, REUSED, assert_damage_tracked_run_matches_full_paint,
    assert_layered_run_matches_full_paint, paint_node,
};
use crate::{FrameKind, TouchEvent, TreeUi};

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

/// Accents set far outside a short line box are re-recorded where they were and where they land.
#[test]
fn tightly_set_accented_text_patches_like_a_full_frame() {
    let tight = |content: &str| {
        page(vec![
            tile(Color::from_rgb(200, 40, 40)),
            text(
                content,
                TextStyle {
                    size: 72,
                    line_height: 0.3,
                    color: INK,
                    family: FontFamily::DeckSans,
                    ..TextStyle::default()
                },
            ),
            tile(Color::from_rgb(40, 120, 200)),
        ])
    };
    let Some(outcomes) = fresh_frames(&[tight("ÅÝgjpq"), tight("x"), tight("ÅÝgjpqÅ")]) else {
        return;
    };
    assert_eq!(outcomes[1..], [PATCHED, PATCHED], "{outcomes:?}");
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
    assert_fresh_frames(&[tree.clone(), tree.clone()], &[CAPTURED, REUSED]);
    let Some(repainted) = fresh_repaints(&[tree.clone(), tree.clone(), tree]) else {
        return;
    };
    assert_eq!(
        repainted[1..],
        [0, 0],
        "over a kept target with nothing moved, a reuse repaints nothing"
    );
}

/// Paint each tree fresh, then [`REPLAYS`] replays of it, repainting only what moved,
/// and return how much of the surface each fresh frame repainted.
fn fresh_repaints(trees: &[Node]) -> Option<Vec<usize>> {
    let repainted = assert_damage_tracked_run_matches_full_paint(SIZE, |run| {
        let mut tree = TreeUi::new(run.now());
        for node in trees {
            paint_node(run, &mut tree, node, FrameKind::Fresh);
            for _ in 0..REPLAYS {
                paint_node(run, &mut tree, node, FrameKind::AnimationOnly);
            }
        }
    })?;
    Some(repainted.into_iter().step_by(REPLAYS + 1).collect())
}

#[test]
fn a_patch_over_a_kept_target_repaints_only_what_changed() {
    let trees: Vec<Node> = [10, 30, 50, 70]
        .into_iter()
        .map(|value| page(vec![label("Brightness"), slider(value)]))
        .collect();
    let Some(repainted) = fresh_repaints(&trees) else {
        return;
    };
    let surface = usize::try_from(SIZE.0 * SIZE.1).expect("BUG: a test surface fits usize");
    assert_eq!(repainted[0], surface, "the first frame captures");
    for (step, pixels) in repainted.iter().enumerate().skip(1) {
        assert!(
            *pixels * 4 < surface,
            "step {step} repainted {pixels} of {surface} px: {repainted:?}"
        );
    }
}

/// A bar beside a label, starting `x` px into its canvas
/// and sliding `reach` px along it, `period_ms` per pass.
fn busy(period_ms: u32, x: f32, reach: f32) -> Node {
    page(vec![row(
        PropsData::default(),
        [
            canvas(
                PropsData {
                    width: 80.0,
                    height: 40.0,
                    ..PropsData::default()
                },
                [Draw::rect(x, 4.0, 16.0, 32.0, INK).animate(
                    AnimProperty::TranslateX,
                    0.0,
                    reach,
                    period_ms,
                    Easing::Linear,
                    LoopMode::Forever,
                )],
            ),
            label("Busy"),
        ],
    )])
}

/// A new tree that only changes an animation reuses the layer over a kept target
/// and repaints only what moved.
#[test]
fn a_dynamic_change_over_a_kept_target_reuses_the_layer() {
    let trees = [
        busy(900, 12.0, 8.0),
        busy(300, 12.0, 8.0),
        busy(900, 12.0, 8.0),
    ];
    assert_fresh_frames(&trees, &[CAPTURED, REUSED, REUSED]);
    let Some(repainted) = fresh_repaints(&trees) else {
        return;
    };
    let surface = usize::try_from(SIZE.0 * SIZE.1).expect("BUG: a test surface fits usize");
    assert!(
        repainted.iter().skip(1).all(|pixels| *pixels < surface),
        "a changed animation repaints only what moved: {repainted:?}"
    );
}

/// The damage history, not the diff, has to cover a dynamic draw that a new tree moves
/// somewhere it was not before, as the layer is reused under it.
#[test]
fn a_dynamic_draw_moved_somewhere_new_repaints_like_a_full_frame() {
    let trees = [
        busy(900, 12.0, 8.0),
        busy(900, 12.0, 8.0),
        busy(900, 52.0, 8.0),
    ];
    assert_fresh_frames(&trees, &[CAPTURED, REUSED, REUSED]);
    let Some(repainted) = fresh_repaints(&trees) else {
        return;
    };
    let surface = usize::try_from(SIZE.0 * SIZE.1).expect("BUG: a test surface fits usize");
    assert!(
        repainted[2] < surface,
        "the move paints over the kept target: {repainted:?}"
    );
}

#[test]
fn a_held_button_patches_its_pressed_look_in() {
    let tree = page(vec![make_button(
        "go",
        "Go",
        ButtonStyle::Primary,
        ButtonSize::Normal,
        None,
        false,
        None,
    )]);
    let outcomes = assert_layered_run_matches_full_paint(SIZE, |run| {
        let mut ui = TreeUi::new(run.now());
        paint_node(run, &mut ui, &tree, FrameKind::Fresh);
        let (x, y) = ui
            .element_bounds("go")
            .expect("BUG: the page lays out its button")
            .centre();
        let (x, y) = (f64::from(x), f64::from(y));
        ui.push_touch(TouchEvent::Down { id: 0, x, y });
        paint_node(run, &mut ui, &tree, FrameKind::Fresh);
        assert!(ui.is_pressed("go"), "the press lands on the button");
        paint_node(run, &mut ui, &tree, FrameKind::AnimationOnly);
        ui.push_touch(TouchEvent::Up { id: 0 });
        paint_node(run, &mut ui, &tree, FrameKind::Fresh);
    });
    if let Some(outcomes) = outcomes {
        assert_eq!(outcomes, [CAPTURED, PATCHED, REUSED, PATCHED]);
    }
}

const LIST_ROWS: usize = 12;

/// A page with a short scroll list of `rows` buttons, `relabelled` showing "Changed".
fn scrolled_list(rows: usize, relabelled: usize) -> Node {
    let rows = (0..rows).map(|index| {
        let caption = if index == relabelled {
            String::from("Changed")
        } else {
            format!("Row {index}")
        };
        make_button(
            format!("row-{index}"),
            caption,
            ButtonStyle::Secondary,
            ButtonSize::Normal,
            None,
            false,
            None,
        )
    });
    page(vec![
        label("Devices"),
        scroll(
            "list",
            PropsData {
                height: 120.0,
                gap: 8.0,
                ..PropsData::default()
            },
            rows,
        ),
    ])
}

#[test]
fn a_change_inside_a_scrolled_list_patches_its_visible_rows() {
    const SCROLLED_INTO_VIEW: usize = 6;
    let before = scrolled_list(LIST_ROWS, usize::MAX);
    let after = scrolled_list(LIST_ROWS, SCROLLED_INTO_VIEW);
    let script = |run: &mut super::GlRun<'_>| {
        let mut ui = TreeUi::new(run.now());
        paint_node(run, &mut ui, &before, FrameKind::Fresh);
        let changed_row = format!("row-{SCROLLED_INTO_VIEW}");
        assert_eq!(
            ui.element_bounds(&changed_row),
            None,
            "the row starts out of view"
        );
        let first_row = ui
            .element_bounds("row-0")
            .expect("BUG: the list lays out its first row");
        // Beside the rows, so the press lands on the list rather than on a button.
        let (x, mut y) = (300.0, f64::from(first_row.centre().1));
        ui.push_touch(TouchEvent::Down { id: 0, x, y });
        paint_node(run, &mut ui, &before, FrameKind::Fresh);
        for _ in 0..8 {
            y -= 30.0;
            ui.push_touch(TouchEvent::Motion { id: 0, x, y });
            paint_node(run, &mut ui, &before, FrameKind::Fresh);
        }
        ui.push_touch(TouchEvent::Up { id: 0 });
        paint_node(run, &mut ui, &before, FrameKind::Fresh);
        paint_node(run, &mut ui, &before, FrameKind::AnimationOnly);
        assert!(
            ui.element_bounds(&changed_row).is_some(),
            "the drag scrolls the row into view"
        );
        paint_node(run, &mut ui, &after, FrameKind::Fresh);
    };
    let Some(outcomes) = assert_layered_run_matches_full_paint(SIZE, script) else {
        return;
    };
    assert_eq!(outcomes.last(), Some(&PATCHED), "{outcomes:?}");
    let repainted = assert_damage_tracked_run_matches_full_paint(SIZE, script)
        .expect("BUG: the layered run above had a GL context");
    let surface = usize::try_from(SIZE.0 * SIZE.1).expect("BUG: the surface fits usize");
    assert!(
        repainted.last().is_some_and(|pixels| *pixels < surface),
        "the change repaints part of a kept target: {repainted:?}"
    );
}

#[test]
fn a_held_scrollbar_patches_its_wide_look_in_and_out() {
    let tree = scrolled_list(LIST_ROWS, usize::MAX);
    let script = |run: &mut super::GlRun<'_>| {
        let mut ui = TreeUi::new(run.now());
        paint_node(run, &mut ui, &tree, FrameKind::Fresh);
        let list = ui
            .element_bounds("list")
            .expect("BUG: the page lays out its list");
        let (x, y) = (f64::from(list.right() - 4.0), f64::from(list.centre().1));
        ui.push_touch(TouchEvent::Down { id: 0, x, y });
        paint_node(run, &mut ui, &tree, FrameKind::Fresh);
        assert!(
            ui.is_pressed("list::sbar"),
            "the press lands on the scrollbar"
        );
        paint_node(run, &mut ui, &tree, FrameKind::AnimationOnly);
        ui.push_touch(TouchEvent::Up { id: 0 });
        paint_node(run, &mut ui, &tree, FrameKind::Fresh);
        for _ in 0..REPLAYS {
            paint_node(run, &mut ui, &tree, FrameKind::AnimationOnly);
        }
    };
    let Some(outcomes) = assert_layered_run_matches_full_paint(SIZE, script) else {
        return;
    };
    assert_eq!(outcomes[3], PATCHED, "the release: {outcomes:?}");
}

#[test]
fn a_list_that_shrinks_under_its_end_repaints_at_the_settled_offset() {
    let full = scrolled_list(LIST_ROWS, usize::MAX);
    let shorter = scrolled_list(LIST_ROWS - 1, usize::MAX);
    let last_row = format!("row-{}", LIST_ROWS - 1);
    let script = |run: &mut super::GlRun<'_>| {
        let mut ui = TreeUi::new(run.now());
        paint_node(run, &mut ui, &full, FrameKind::Fresh);
        let list = ui
            .element_bounds("list")
            .expect("BUG: the page lays out its list");
        let x = f64::from(list.right() - 4.0);
        ui.push_touch(TouchEvent::Down {
            id: 0,
            x,
            y: f64::from(list.y + 2.0),
        });
        paint_node(run, &mut ui, &full, FrameKind::Fresh);
        ui.push_touch(TouchEvent::Motion {
            id: 0,
            x,
            y: f64::from(list.bottom() + 200.0),
        });
        paint_node(run, &mut ui, &full, FrameKind::Fresh);
        ui.push_touch(TouchEvent::Up { id: 0 });
        paint_node(run, &mut ui, &full, FrameKind::Fresh);
        paint_node(run, &mut ui, &full, FrameKind::AnimationOnly);
        assert!(
            ui.element_bounds(&last_row).is_some(),
            "the scrollbar drag takes the list to its end"
        );
        paint_node(run, &mut ui, &shorter, FrameKind::Fresh);
    };
    let Some(outcomes) = assert_layered_run_matches_full_paint(SIZE, script) else {
        return;
    };
    assert_eq!(
        outcomes[3..5],
        [CAPTURED, REUSED],
        "the layer is held with its nodes when the list shrinks: {outcomes:?}"
    );
}

#[test]
fn a_change_inside_an_open_modal_leaves_the_layer_alone() {
    // Past the modal's open animation, so the body change is all that moves.
    const SETTLE: usize = 24;
    let with_modal = |minutes: &str| {
        col(
            PropsData::default(),
            [
                page(vec![label("Brightness"), slider(40)]),
                modal("timer", true, "Timer", vec![label(minutes)], None),
            ],
        )
    };
    let script = |run: &mut super::GlRun<'_>| {
        let mut ui = TreeUi::new(run.now());
        paint_node(run, &mut ui, &with_modal("3 min"), FrameKind::Fresh);
        for _ in 0..SETTLE {
            paint_node(run, &mut ui, &with_modal("3 min"), FrameKind::AnimationOnly);
        }
        paint_node(run, &mut ui, &with_modal("2 min"), FrameKind::Fresh);
    };
    let Some(outcomes) = assert_layered_run_matches_full_paint(SIZE, script) else {
        return;
    };
    assert_eq!(outcomes.last(), Some(&REUSED), "{outcomes:?}");
}

/// A switcher of `tabs` icon tabs, squeezed into a box shorter than its icons.
fn squeezed_switcher(tabs: usize) -> Node {
    let tabs = (0..tabs)
        .map(|tab| SwitcherTab {
            icon: Some(ICON_INFO),
            click_id: format!("tab-{tab}"),
        })
        .collect();
    col(
        PropsData {
            height: 6.0,
            ..PropsData::default()
        },
        [switcher_with_ids(0, false, tabs)],
    )
}

#[test]
fn a_change_beside_a_squeezed_switcher_patches_the_layer() {
    let column = |title: &str| {
        page(vec![col(
            PropsData {
                gap: 4.0,
                ..PropsData::default()
            },
            [
                notification(NotificationKind::Info, title, ""),
                squeezed_switcher(3),
            ],
        )])
    };
    assert_fresh_frames(
        &[column("Paired"), column("Pairing failed")],
        &[CAPTURED, PATCHED],
    );
}

#[test]
fn a_narrow_notification_changing_its_title_patches_the_layer() {
    let narrow = |title: &str| {
        page(vec![col(
            PropsData {
                width: 30.0,
                ..PropsData::default()
            },
            [notification(NotificationKind::Info, title, "")],
        )])
    };
    assert_fresh_frames(
        &[narrow("Paired"), narrow("Pairing failed")],
        &[CAPTURED, PATCHED],
    );
}

#[test]
fn a_squeezed_switcher_losing_a_tab_patches_the_layer() {
    assert_fresh_frames(
        &[
            page(vec![squeezed_switcher(3)]),
            page(vec![squeezed_switcher(2)]),
        ],
        &[CAPTURED, PATCHED],
    );
}

#[test]
fn a_short_scroll_container_dropping_its_scrollbar_patches_the_layer() {
    // A label keeps its height in the container, where an empty box would shrink.
    let list = |rows: Vec<Node>| {
        page(vec![scroll(
            "list",
            PropsData {
                height: 10.0,
                ..PropsData::default()
            },
            rows,
        )])
    };
    assert_fresh_frames(
        &[list(vec![label("Kitchen")]), list(Vec::new())],
        &[CAPTURED, PATCHED],
    );
}

#[test]
fn a_tag_shorter_than_its_icon_patches_the_layer() {
    let pill = |kind: TagKind| {
        page(vec![row(
            PropsData::default(),
            [tag(kind, TagIcon::Default, col(PropsData::default(), []))],
        )])
    };
    assert_fresh_frames(
        &[pill(TagKind::Info), pill(TagKind::Warning)],
        &[CAPTURED, PATCHED],
    );
}

#[test]
fn a_box_thinner_than_its_border_patches_the_layer() {
    let bar = |border_color: Color| {
        page(vec![col(
            PropsData {
                width: 120.0,
                height: 2.0,
                border_width: 6.0,
                border_color,
                ..PropsData::default()
            },
            [],
        )])
    };
    assert_fresh_frames(
        &[
            bar(Color::from_rgb(80, 160, 255)),
            bar(Color::from_rgb(220, 70, 60)),
        ],
        &[CAPTURED, PATCHED],
    );
}
