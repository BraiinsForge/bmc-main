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

use super::*;
use crate::renderer::test_support::ShapingRecorder;

/// A content size no layout of the trees here produces,
/// so a frame reporting it reused the kept layout.
const PLANTED: (f32, f32) = (7.0, 7.0);

/// Lay `tree` out on a `size`² surface, telling the walk
/// whether it is the tree last laid out, and return
/// the content size the frame reports.
fn frame(state: &mut WalkState, tree: &Node, size: f32, same_tree: bool) -> (f32, f32) {
    let intl = bmc_intl::formatter(bmc_intl::Language::default());
    frame_worded_by(&intl, state, tree, size, same_tree)
}

fn frame_worded_by(
    intl: &bmc_intl::Intl,
    state: &mut WalkState,
    tree: &Node,
    size: f32,
    same_tree: bool,
) -> (f32, f32) {
    let mut ctx = state.context(16, 0, intl);
    if same_tree {
        ctx.layout_cache = std::mem::take(&mut ctx.layout_cache).for_the_same_tree();
    }
    layout_and_render(
        tree,
        size,
        size,
        &mut ShapingRecorder::new(size, size),
        &mut FrameTimings::default(),
        &mut ctx,
    )
    .expect("BUG: layout_and_render must succeed for a plain tree")
    .0
    .content_size
}

fn plain_tree() -> Node {
    Node::Column(PropsData::default(), vec![Node::Spacer { flex: 1.0 }])
}

/// Lay `tree` out once and plant [`PLANTED`] in the layout it kept.
fn kept_with_planted_size(tree: &Node) -> WalkState {
    let mut state = WalkState::default();
    frame(&mut state, tree, 200.0, false);
    state
        .laid_out
        .as_mut()
        .expect("BUG: a plain tree keeps its layout")
        .content_size = PLANTED;
    state
}

#[test]
fn a_replay_of_the_same_tree_reuses_its_layout_and_a_fresh_frame_does_not() {
    let tree = plain_tree();
    let mut replayed = kept_with_planted_size(&tree);
    let mut fresh = kept_with_planted_size(&tree);

    assert_eq!(
        (
            frame(&mut replayed, &tree, 200.0, true),
            frame(&mut fresh, &tree, 200.0, false) == PLANTED,
        ),
        (PLANTED, false)
    );
}

#[test]
fn a_replay_at_another_size_lays_the_tree_out_again() {
    let tree = plain_tree();
    let mut state = kept_with_planted_size(&tree);

    assert_ne!(
        frame(&mut state, &tree, 100.0, true),
        PLANTED,
        "a layout kept at 200 px does not fit a 100 px surface"
    );
}

#[test]
fn a_replay_in_another_language_lays_the_tree_out_again() {
    let tree = plain_tree();
    let mut state = kept_with_planted_size(&tree);
    let chinese = bmc_intl::formatter(bmc_intl::Language::ZH);

    assert_ne!(
        frame_worded_by(&chinese, &mut state, &tree, 200.0, true),
        PLANTED,
        "a kept layout holds its paragraphs in the old language's case"
    );
}

#[test]
fn a_tree_with_a_relative_time_or_a_modal_keeps_no_layout() {
    let rel_time = Node::Column(
        PropsData::default(),
        vec![Node::RelTime {
            anchor: 0,
            format: RelTimeFormat {
                length: RelTimeLength::Short,
                segments: RelTimeSegments::Single,
                breaks: RelTimeBreaks::Anywhere,
            },
            clamp: RelTimeClamp::default(),
            style: TextStyle::default(),
        }],
    );
    for (tree, what) in [
        (rel_time, "relative time, whose words follow the clock"),
        (
            super::modal::modal_tree(true),
            "modal, whose rendering lays its body out in the same taffy tree",
        ),
    ] {
        let mut state = WalkState::default();
        frame(&mut state, &tree, 200.0, false);
        assert!(state.laid_out.is_none(), "a tree with a {what}");
    }
}
