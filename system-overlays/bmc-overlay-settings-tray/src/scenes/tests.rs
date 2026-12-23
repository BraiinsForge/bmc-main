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

use std::time::Instant;

use bmc_system_overlay::{ListedScene, SceneManagementRequest, SceneOutcome, SceneResult};

use super::editor::grid::tests::DECK;
use super::{
    HIGHLIGHT_FOR, MOVE_TO_BOTTOM_KEY, PAGE_SIZE, REORDER_KEY, REQUEST_TIMEOUT, Scenes, editor,
    row_key, switch_key,
};
use crate::ui::settings::scenes::{PendingSwitch, Refusal};

fn scene(id: &str, enabled: bool) -> ListedScene {
    ListedScene {
        id: id.to_owned(),
        revision: 0,
        widgets: Vec::new(),
        enabled,
        current: false,
    }
}

/// `count` scenes, all on, `s0` first.
fn scenes(count: usize) -> Vec<ListedScene> {
    (0..count).map(|n| scene(&format!("s{n}"), true)).collect()
}

fn refusals(list: &Scenes) -> Vec<(String, Refusal)> {
    list.view()
        .refused
        .into_iter()
        .map(|refused| (refused.id, refused.refusal))
        .collect()
}

#[test]
fn the_only_scene_on_may_be_switched_off() {
    let listed = [scene("a", true), scene("b", false)];
    let mut list = Scenes::default();
    let asked = list.tap(&switch_key("a"), &listed, &[], None, DECK, Instant::now());
    assert!(matches!(
        asked,
        Some(SceneManagementRequest::SetEnabled { enabled: false, .. })
    ));
}

#[test]
fn a_switch_bmc_refuses_flips_back_and_says_why() {
    let listed = scenes(2);
    let mut list = Scenes::default();
    let now = Instant::now();
    let Some(SceneManagementRequest::SetEnabled { serial, .. }) =
        list.tap(&switch_key("s0"), &listed, &[], None, DECK, now)
    else {
        panic!("BUG: a switch with another scene on asks bmc");
    };
    let result = SceneResult {
        serial,
        outcome: SceneOutcome::Busy,
        scene: None,
    };
    list.on_result(&result, &listed, now);
    assert_eq!(
        (list.view().switching, refusals(&list)),
        (Vec::new(), vec![("s0".to_owned(), Refusal::Busy)])
    );
}

#[test]
fn a_switch_bmc_never_answers_lets_go_after_the_timeout() {
    let listed = scenes(2);
    let mut list = Scenes::default();
    let now = Instant::now();
    let _ = list.tap(&switch_key("s0"), &listed, &[], None, DECK, now);
    list.tick(now + REQUEST_TIMEOUT);
    assert_eq!(list.view().switching, Vec::<PendingSwitch>::new());
}

#[test]
fn a_tapped_row_opens_the_editor_even_when_switched_off() {
    let listed = [scene("a", true), scene("b", false)];
    let mut list = Scenes::default();
    let asked = list.tap(&row_key("b"), &listed, &[], None, DECK, Instant::now());
    assert_eq!((asked, list.editor_view().is_some()), (None, true));
}

#[test]
fn a_row_tapped_while_reordering_is_selected_not_edited() {
    let listed = scenes(3);
    let mut list = Scenes::default();
    let now = Instant::now();
    let _ = list.tap(REORDER_KEY, &listed, &[], None, DECK, now);
    let asked = list.tap(&row_key("s1"), &listed, &[], None, DECK, now);
    let selected = list.view().reorder.and_then(|reorder| reorder.selected);
    assert_eq!(
        (asked, selected, list.editor_view().is_some()),
        (None, Some("s1".to_owned()), false)
    );
}

#[test]
fn to_bottom_moves_the_selection_last_and_the_page_follows_it() {
    let listed = scenes(PAGE_SIZE + 1);
    let mut list = Scenes::default();
    let now = Instant::now();
    let _ = list.tap(REORDER_KEY, &listed, &[], None, DECK, now);
    let _ = list.tap(&row_key("s0"), &listed, &[], None, DECK, now);
    let Some(SceneManagementRequest::Move {
        serial, to_index, ..
    }) = list.tap(MOVE_TO_BOTTOM_KEY, &listed, &[], None, DECK, now)
    else {
        panic!("BUG: To bottom moves a scene that is not last");
    };
    let mut moved = listed.clone();
    moved.rotate_left(1);
    list.on_result(
        &SceneResult {
            serial,
            outcome: SceneOutcome::Ok,
            scene: None,
        },
        &moved,
        now,
    );
    assert_eq!((to_index, list.view().page), (5, 1));
}

#[test]
fn the_page_opens_on_the_scene_on_screen() {
    let mut listed = scenes(PAGE_SIZE + 2);
    listed[PAGE_SIZE + 1].current = true;
    let mut list = Scenes::default();
    list.open(Some(&listed));
    assert_eq!(list.view().page, 1);
}

/// Opens the editor on scene `id` and saves it, as bmc answers.
fn save_in_the_editor(list: &mut Scenes, listed: &[ListedScene], id: &str, now: Instant) {
    let _ = list.tap(&row_key(id), listed, &[], None, DECK, now);
    let Some(SceneManagementRequest::Save { serial, .. }) =
        list.tap(editor::SAVE_KEY, listed, &[], None, DECK, now)
    else {
        panic!("BUG: Save sends the scene");
    };
    list.on_result(
        &SceneResult {
            serial,
            outcome: SceneOutcome::Ok,
            scene: Some(id.to_owned()),
        },
        listed,
        now,
    );
}

#[test]
fn a_save_in_the_editor_turns_to_the_scene_and_highlights_it() {
    let listed = scenes(PAGE_SIZE + 2);
    let mut list = Scenes::default();
    let now = Instant::now();

    save_in_the_editor(&mut list, &listed, "s6", now);

    let view = list.view();
    assert_eq!((view.page, view.highlighted.as_deref()), (1, Some("s6")));
}

#[test]
fn the_highlight_fades_after_a_few_seconds() {
    let listed = scenes(1);
    let mut list = Scenes::default();
    let now = Instant::now();
    save_in_the_editor(&mut list, &listed, "s0", now);

    list.tick(now + HIGHLIGHT_FOR);

    assert_eq!(list.view().highlighted, None);
}
