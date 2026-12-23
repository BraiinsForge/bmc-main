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

use std::time::{Duration, Instant};

use bmc_system_overlay::{
    InstalledWidget, ListedScene, ListedWidget, SavedWidget, SceneManagementRequest, SceneOutcome,
    SceneResult, WidgetSize,
};

use super::grid::tests::{DECK, placed};
use super::grid::{Cell, Direction};
use super::{
    CLOSE_KEY, DELETE_CONFIRM_KEY, DELETE_KEY, EditorAnswer, EditorTap, REMOVE_KEY, SAVE_KEY,
    STAGE_KEY, SceneEditor, block_key, cell_key, move_key, pick_key, resize_key,
};
use crate::ui::settings::scenes::editor::EditorRefusal;

fn installed() -> Vec<InstalledWidget> {
    vec![
        InstalledWidget {
            id: "clock".to_owned(),
            name: "Clock".to_owned(),
            sizes: vec![WidgetSize::Small, WidgetSize::Large, WidgetSize::Full],
        },
        InstalledWidget {
            id: "calendar".to_owned(),
            name: "Calendar".to_owned(),
            sizes: vec![WidgetSize::Medium],
        },
    ]
}

fn scene_of(widgets: Vec<ListedWidget>) -> ListedScene {
    ListedScene {
        id: "s1".to_owned(),
        revision: REVISION,
        widgets,
        enabled: true,
        current: false,
    }
}

/// The revision the scenes are listed at.
const REVISION: u32 = 7;

fn tap(editor: &mut SceneEditor, key: &str) -> EditorTap {
    editor.tap(key, &installed(), None, 1, Instant::now())
}

/// A tap while the Deck has room for `room` more widgets.
fn tap_with_room(editor: &mut SceneEditor, key: &str, room: usize) -> EditorTap {
    editor.tap(key, &installed(), Some(room), 1, Instant::now())
}

fn answer(editor: &mut SceneEditor, outcome: SceneOutcome, scene: Option<&str>) -> EditorAnswer {
    answer_after(editor, outcome, scene, &[])
}

/// bmc's answer, after the list `scenes` it sent ahead of it.
fn answer_after(
    editor: &mut SceneEditor,
    outcome: SceneOutcome,
    scene: Option<&str>,
    scenes: &[ListedScene],
) -> EditorAnswer {
    editor.on_result(
        &SceneResult {
            serial: 1,
            outcome,
            scene: scene.map(str::to_owned),
        },
        scenes,
        Instant::now(),
    )
}

/// A new scene with a clock picked into slot `row`, `col`.
fn new_with_clock(row: u8, col: u8) -> SceneEditor {
    let mut editor = SceneEditor::new_scene(DECK);
    tap(&mut editor, &cell_key(row, col));
    tap(&mut editor, &pick_key("clock"));
    editor
}

fn clock_at(id: Option<&str>, size: WidgetSize, row: u8, col: u8) -> SavedWidget {
    SavedWidget {
        id: id.map(str::to_owned),
        widget_type: "clock".to_owned(),
        size,
        row,
        col,
    }
}

#[test]
fn a_picked_widget_goes_into_the_draft_at_its_smallest_size_and_is_selected() {
    let editor = new_with_clock(1, 3);

    let view = editor.view();
    let drafted: Vec<_> = view
        .widgets
        .iter()
        .map(|widget| {
            (
                widget.widget_type.as_str(),
                widget.size,
                widget.row,
                widget.col,
            )
        })
        .collect();
    assert_eq!(
        (drafted, view.selected.is_some()),
        (vec![("clock", WidgetSize::Small, 1, 3)], true)
    );
}

#[test]
fn edits_to_the_draft_send_nothing() {
    let mut editor = new_with_clock(0, 0);

    let sent: Vec<_> = [
        resize_key(WidgetSize::Large),
        move_key(Direction::Right),
        REMOVE_KEY,
    ]
    .into_iter()
    .map(|key| tap(&mut editor, key))
    .collect();

    assert!(
        sent.iter().all(|tapped| *tapped == EditorTap::Stay(None)),
        "{sent:?}"
    );
}

#[test]
fn add_sends_the_whole_draft_as_one_new_scene() {
    let mut editor = new_with_clock(1, 3);

    let added = tap(&mut editor, SAVE_KEY);

    assert_eq!(
        added,
        EditorTap::Stay(Some(SceneManagementRequest::Save {
            serial: 1,
            id: None,
            revision: 0,
            widgets: vec![clock_at(None, WidgetSize::Small, 1, 3)],
        }))
    );
}

#[test]
fn add_on_a_scene_with_nothing_placed_still_makes_it() {
    let mut editor = SceneEditor::new_scene(DECK);

    let added = tap(&mut editor, SAVE_KEY);

    assert_eq!(
        added,
        EditorTap::Stay(Some(SceneManagementRequest::Save {
            serial: 1,
            id: None,
            revision: 0,
            widgets: Vec::new(),
        }))
    );
}

#[test]
fn save_keeps_the_ids_of_the_widgets_the_scene_holds() {
    let scene = scene_of(vec![placed("w1", WidgetSize::Small, 0, 0)]);
    let mut editor = SceneEditor::existing(&scene, DECK);
    tap(&mut editor, &block_key("w1"));
    tap(&mut editor, move_key(Direction::Down));

    let saved = tap(&mut editor, SAVE_KEY);

    assert_eq!(
        saved,
        EditorTap::Stay(Some(SceneManagementRequest::Save {
            serial: 1,
            id: Some("s1".to_owned()),
            revision: REVISION,
            widgets: vec![clock_at(Some("w1"), WidgetSize::Small, 1, 0)],
        }))
    );
}

#[test]
fn close_leaves_without_sending_the_draft() {
    let mut editor = new_with_clock(0, 0);

    let left = tap(&mut editor, CLOSE_KEY);

    assert_eq!(left, EditorTap::Leave(None));
}

#[test]
fn a_saved_scene_is_pointed_out_in_the_list() {
    let mut editor = new_with_clock(0, 0);
    tap(&mut editor, SAVE_KEY);

    let saved = answer(&mut editor, SceneOutcome::Ok, Some("s9"));

    assert_eq!(saved, EditorAnswer::Saved("s9".to_owned()));
}

#[test]
fn a_refused_save_keeps_the_draft_and_says_why() {
    let mut editor = new_with_clock(0, 0);
    tap(&mut editor, SAVE_KEY);

    let stays = answer(&mut editor, SceneOutcome::CapacityFull, None);

    let view = editor.view();
    assert_eq!(
        (stays, view.refusal, view.widgets.len(), view.saving),
        (
            EditorAnswer::Stay,
            Some(EditorRefusal::CapacityFull),
            1,
            false
        )
    );
}

#[test]
fn nothing_changes_while_a_save_is_out() {
    let mut editor = new_with_clock(0, 0);
    tap(&mut editor, SAVE_KEY);

    let ignored = tap(&mut editor, REMOVE_KEY);

    assert_eq!(
        (ignored, editor.view().widgets.len()),
        (EditorTap::Stay(None), 1)
    );
}

#[test]
fn delete_on_a_new_scene_just_leaves() {
    let mut editor = new_with_clock(0, 0);
    tap(&mut editor, STAGE_KEY);

    let left = tap(&mut editor, DELETE_KEY);

    assert_eq!(left, EditorTap::Leave(None));
}

#[test]
fn deleting_a_scene_asks_first() {
    let mut editor = SceneEditor::existing(&scene_of(Vec::new()), DECK);

    let asked = tap(&mut editor, DELETE_KEY);

    assert_eq!(
        (asked, editor.view().confirm_delete),
        (EditorTap::Stay(None), true)
    );
}

#[test]
fn a_delete_while_the_deck_is_busy_says_so() {
    let mut editor = SceneEditor::existing(&scene_of(Vec::new()), DECK);
    tap(&mut editor, DELETE_KEY);
    tap(&mut editor, DELETE_CONFIRM_KEY);

    let stays = answer(&mut editor, SceneOutcome::Busy, None);

    assert_eq!(
        (stays, editor.view().refusal),
        (EditorAnswer::Stay, Some(EditorRefusal::Busy))
    );
}

#[test]
fn a_scene_gone_from_the_list_ends_the_editor() {
    let editor = SceneEditor::existing(&scene_of(Vec::new()), DECK);

    assert!(!editor.on_list(&[]));
}

#[test]
fn a_greyed_widget_is_not_placed() {
    let scene = scene_of(vec![
        placed("w1", WidgetSize::Small, 0, 0),
        placed("w2", WidgetSize::Small, 0, 2),
    ]);
    let mut editor = SceneEditor::existing(&scene, DECK);
    tap(&mut editor, &cell_key(0, 1));

    tap(&mut editor, &pick_key("calendar"));

    assert_eq!(
        editor.view().widgets.len(),
        2,
        "the calendar is two slots wide, and the slot between w1 and w2 is one"
    );
}

#[test]
fn a_full_deck_opens_no_picker_and_says_so() {
    let mut editor = SceneEditor::existing(&scene_of(Vec::new()), DECK);

    tap_with_room(&mut editor, &cell_key(0, 0), 0);

    let view = editor.view();
    assert_eq!(
        (view.picker, view.refusal),
        (None, Some(EditorRefusal::CapacityFull))
    );
}

#[test]
fn the_draft_takes_the_room_its_added_widgets_need() {
    let mut editor = SceneEditor::existing(&scene_of(Vec::new()), DECK);
    tap_with_room(&mut editor, &cell_key(0, 0), 1);
    tap_with_room(&mut editor, &pick_key("clock"), 1);
    tap_with_room(&mut editor, STAGE_KEY, 1);

    tap_with_room(&mut editor, &cell_key(1, 3), 1);

    assert_eq!(
        editor.view().picker,
        None,
        "the one widget of room is drafted"
    );
}

#[test]
fn a_scene_switched_off_takes_widgets_on_a_full_deck() {
    let mut editor = SceneEditor::existing(
        &ListedScene {
            enabled: false,
            ..scene_of(Vec::new())
        },
        DECK,
    );

    tap_with_room(&mut editor, &cell_key(0, 0), 0);

    assert!(
        editor.view().picker.is_some(),
        "an off scene runs no widget"
    );
}

#[test]
fn a_tap_on_free_space_opens_the_picker_in_place_of_the_tapped_widget() {
    let mut editor =
        SceneEditor::existing(&scene_of(vec![placed("w1", WidgetSize::Small, 0, 0)]), DECK);
    tap(&mut editor, &block_key("w1"));

    tap(&mut editor, &cell_key(0, 2));

    let view = editor.view();
    assert_eq!(
        (view.selected, view.picker),
        (None, Some(Cell { row: 0, col: 2 }))
    );
}

#[test]
fn the_tapped_widget_is_put_away_by_a_second_tap_or_one_beside_the_slots() {
    let mut editor =
        SceneEditor::existing(&scene_of(vec![placed("w1", WidgetSize::Small, 0, 0)]), DECK);
    let mut put_away = Vec::new();
    for key in [block_key("w1"), STAGE_KEY.to_owned()] {
        tap(&mut editor, &block_key("w1"));
        tap(&mut editor, &key);
        put_away.push(editor.view().selected);
    }

    assert_eq!(put_away, [None, None]);
}

#[test]
fn a_resize_without_room_blinks_what_is_in_the_way() {
    let mut editor = SceneEditor::existing(
        &scene_of(vec![
            placed("w1", WidgetSize::Small, 0, 0),
            placed("w2", WidgetSize::Small, 0, 1),
            placed("w3", WidgetSize::Small, 1, 0),
            placed("w4", WidgetSize::Small, 1, 1),
        ]),
        DECK,
    );
    tap(&mut editor, &block_key("w1"));

    tap(&mut editor, resize_key(WidgetSize::Large));

    assert_eq!(
        editor.view().blinking,
        ["w2".to_owned(), "w3".to_owned(), "w4".to_owned()]
    );
}

#[test]
fn the_blink_stops_after_two_blinks() {
    let mut editor =
        SceneEditor::existing(&scene_of(vec![placed("w1", WidgetSize::Small, 0, 0)]), DECK);
    let start = Instant::now();
    editor.tap(&block_key("w1"), &installed(), None, 1, start);
    editor.tap(move_key(Direction::Up), &installed(), None, 1, start);

    editor.tick(start + Duration::from_millis(800));

    assert!(editor.view().blinking.is_empty());
}

#[test]
fn an_arrow_moves_the_tapped_widget_in_the_draft() {
    let mut editor =
        SceneEditor::existing(&scene_of(vec![placed("w1", WidgetSize::Small, 0, 0)]), DECK);
    tap(&mut editor, &block_key("w1"));

    tap(&mut editor, move_key(Direction::Down));

    assert_eq!(
        editor.view().widgets,
        [placed("w1", WidgetSize::Small, 1, 0)]
    );
}

#[test]
fn a_widget_grown_to_the_whole_screen_takes_it_from_the_top_left() {
    let mut editor = new_with_clock(1, 3);

    tap(&mut editor, resize_key(WidgetSize::Full));

    let view = editor.view();
    let widget = &view.widgets[0];
    assert_eq!(
        (widget.size, widget.row, widget.col),
        (WidgetSize::Full, 0, 0)
    );
}

#[test]
fn a_full_screen_widget_shrinks_and_stays_the_same_widget() {
    let mut editor =
        SceneEditor::existing(&scene_of(vec![placed("w1", WidgetSize::Full, 0, 0)]), DECK);
    tap(&mut editor, &block_key("w1"));

    tap(&mut editor, resize_key(WidgetSize::Small));

    assert_eq!(
        editor.view().widgets,
        [placed("w1", WidgetSize::Small, 0, 0)]
    );
}

#[test]
fn the_whole_screen_blinks_every_other_widget_rather_than_drop_them() {
    let mut editor = SceneEditor::existing(
        &scene_of(vec![
            placed("w1", WidgetSize::Small, 0, 0),
            placed("w2", WidgetSize::Small, 0, 1),
            placed("w3", WidgetSize::Small, 1, 3),
        ]),
        DECK,
    );
    tap(&mut editor, &block_key("w1"));

    tap(&mut editor, resize_key(WidgetSize::Full));

    let view = editor.view();
    assert_eq!(
        (view.blinking, view.widgets.len()),
        (vec!["w2".to_owned(), "w3".to_owned()], 3)
    );
}

#[test]
fn a_conflict_shows_the_scene_as_it_is_now_and_says_why() {
    let mut editor =
        SceneEditor::existing(&scene_of(vec![placed("w1", WidgetSize::Small, 0, 0)]), DECK);
    tap(&mut editor, &block_key("w1"));
    tap(&mut editor, move_key(Direction::Down));
    tap(&mut editor, SAVE_KEY);
    let changed = ListedScene {
        revision: REVISION + 1,
        ..scene_of(vec![placed("w1", WidgetSize::Small, 0, 3)])
    };

    let stays = answer_after(
        &mut editor,
        SceneOutcome::Conflict,
        None,
        std::slice::from_ref(&changed),
    );

    let view = editor.view();
    assert_eq!(
        (stays, view.widgets, view.revision, view.refusal),
        (
            EditorAnswer::Stay,
            changed.widgets,
            REVISION + 1,
            Some(EditorRefusal::Conflict)
        )
    );
}

#[test]
fn a_save_after_a_conflict_names_the_scene_as_it_is_now() {
    let mut editor = SceneEditor::existing(&scene_of(Vec::new()), DECK);
    tap(&mut editor, SAVE_KEY);
    let changed = ListedScene {
        revision: REVISION + 1,
        ..scene_of(Vec::new())
    };
    answer_after(&mut editor, SceneOutcome::Conflict, None, &[changed]);

    let saved = tap(&mut editor, SAVE_KEY);

    assert_eq!(
        saved,
        EditorTap::Stay(Some(SceneManagementRequest::Save {
            serial: 1,
            id: Some("s1".to_owned()),
            revision: REVISION + 1,
            widgets: Vec::new(),
        }))
    );
}
