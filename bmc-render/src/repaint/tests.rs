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

use super::{
    DamageHistory, EXPORT_BUFFERS, FrameRepaint, FrameSource, TargetContents, damage_rects,
};
use crate::interaction::Rect;
use crate::partition::static_layer::{AssetGeneration, FrameTree, LayerCommit, LayerPlan};
use crate::tree::StaticLayer;
use crate::tree::WalkTarget;

/// Only a blit or a patch that presented its rects over a kept target leaves the rest of it alone;
/// one over a cleared target, a capture or a miss repaints all of it.
#[test]
fn only_a_partial_blit_reports_a_damage_repaint() {
    let region = Rect::new(1.0, 2.0, 3.0, 4.0);
    for partial in [StaticLayer::Blitted, StaticLayer::Patched] {
        let repaint = FrameRepaint::of_walk(partial, Some(vec![region]));
        assert!(
            matches!(&repaint, FrameRepaint::Damage { blitted } if blitted == &[region]),
            "got {repaint:?}"
        );
        let over_cleared = FrameRepaint::of_walk(partial, None);
        assert!(
            matches!(over_cleared, FrameRepaint::Full),
            "got {over_cleared:?}"
        );
    }
    for whole in [
        StaticLayer::Captured { empty: false },
        StaticLayer::Missed,
        StaticLayer::Unused,
    ] {
        let repaint = FrameRepaint::of_walk(whole, Some(vec![region]));
        assert!(matches!(repaint, FrameRepaint::Full), "got {repaint:?}");
    }
}

#[test]
fn a_damage_repaint_covers_only_its_blitted_rects() {
    let blitted = vec![
        Rect::new(0.0, 0.0, 10.0, 4.0),
        Rect::new(20.0, 0.0, 5.0, 5.0),
    ];
    assert!((FrameRepaint::Damage { blitted }.area(100.0, 100.0) - 65.0).abs() < f32::EPSILON);
    assert!((FrameRepaint::Full.area(100.0, 50.0) - 5_000.0).abs() < f32::EPSILON);
}

/// A history carrying damage from two walks, as a settled tree has.
fn settled() -> DamageHistory {
    DamageHistory::settled(&[Rect::new(0.0, 0.0, 40.0, 40.0)])
}

/// Asked twice a frame, the damage is worked out once,
/// but a walk that moves the rects must not be answered from the last frame.
#[test]
fn frame_damage_follows_the_rects_it_comes_from() {
    let mut history = settled();
    assert_eq!(
        history.frame_damage(1280.0, 480.0),
        history.frame_damage(1280.0, 480.0)
    );
    let moved = Rect::new(600.0, 200.0, 40.0, 40.0);
    for _ in 0..EXPORT_BUFFERS {
        history.walked(LayerCommit::Reused, false, &[moved]);
    }
    assert_eq!(history.frame_damage(1280.0, 480.0), [moved]);
}

#[test]
fn a_settled_tree_scissors_to_its_damage() {
    assert!(!settled().frame_damage(1280.0, 480.0).is_empty());
}

/// The pair spans the buffer rotation: this frame paints into the buffer the
/// frame *before* last drew, so covering only the newest walk leaves what
/// that one moved unrepainted — a trail behind anything moving.
#[test]
fn the_damage_span_covers_both_walks() {
    let newest = Rect::new(0.0, 0.0, 20.0, 20.0);
    let previous = Rect::new(60.0, 60.0, 20.0, 20.0);

    let damage = damage_rects(&[vec![newest], vec![previous]], 200.0, 200.0)
        .expect("BUG: two small rects are under the cap");

    for stale in [newest, previous] {
        assert!(
            damage.iter().any(|d| d.x <= stale.x
                && d.y <= stale.y
                && d.right() >= stale.right()
                && d.bottom() >= stale.bottom()),
            "{stale:?} is left out of the damage span {damage:?}"
        );
    }
}

/// Fresh buffers hold nothing, while the damage history survives describing
/// a target that no longer exists. Scissoring to it leaves the static half black.
#[test]
fn every_buffer_repaints_in_full_once_all_are_owed() {
    let mut history = settled();
    history.owe_every_buffer();

    for buffer in 0..EXPORT_BUFFERS {
        assert!(
            history.frame_damage(1280.0, 480.0).is_empty(),
            "buffer {buffer} has never been painted, so nothing may be preserved"
        );
        history.painted_in_full();
    }

    assert!(
        !history.frame_damage(1280.0, 480.0).is_empty(),
        "every buffer holds a full frame now, so damage tracking resumes"
    );
}

#[test]
fn painting_in_full_while_nothing_is_owed_stays_settled() {
    let mut history = settled();
    history.painted_in_full();
    assert_eq!(history.owed_full_repaints(), 0);
}

/// What the commit and the frame's freshness say about the static half,
/// as the buffers a walk leaves owed a full repaint.
#[test]
fn a_walk_owes_the_other_buffers_only_when_its_static_half_may_have_changed() {
    for (committed, fresh, owed) in [
        (LayerCommit::Reused, true, 0),
        (LayerCommit::Reused, false, 0),
        (LayerCommit::Missed, true, 0),
        (LayerCommit::Missed, false, 0),
        (LayerCommit::Rewritten, true, EXPORT_BUFFERS - 1),
        (LayerCommit::Rewritten, false, EXPORT_BUFFERS - 1),
        (LayerCommit::Unlayered, true, EXPORT_BUFFERS - 1),
        (LayerCommit::Unlayered, false, 0),
    ] {
        let mut history = settled();
        history.walked(committed, fresh, &[]);
        assert_eq!(
            history.owed_full_repaints(),
            owed,
            "{committed:?}, fresh: {fresh}"
        );
    }
}

#[test]
fn only_a_replay_over_the_layer_with_damage_keeps_the_target() {
    let history = settled();
    assert_eq!(
        history.target_for(true, 1280.0, 480.0),
        TargetContents::Preserved
    );
    assert_eq!(
        history.target_for(false, 1280.0, 480.0),
        TargetContents::Cleared
    );
    assert_eq!(
        DamageHistory::default().target_for(true, 1280.0, 480.0),
        TargetContents::Cleared,
        "nothing moved, so there is nothing to scissor to"
    );
}

#[test]
fn the_last_two_walks_are_what_differs_from_the_buffer_painted_before() {
    let (before, moved) = (
        Rect::new(0.0, 0.0, 10.0, 10.0),
        Rect::new(50.0, 0.0, 10.0, 10.0),
    );
    let mut history = DamageHistory::settled(&[Rect::new(200.0, 0.0, 10.0, 10.0)]);
    history.walked(LayerCommit::Reused, false, &[before]);
    history.walked(LayerCommit::Reused, false, &[moved]);

    let changed = history.last_two_walks();
    assert!(
        changed.len() == 2 && changed.contains(&before) && changed.contains(&moved),
        "the walk two frames back, which the scissor covered, no longer counts: {changed:?}"
    );
}

#[test]
fn overlapping_damage_from_two_walks_merges_into_one_rect() {
    // What the clock produces: a hand's rect from each walk, a couple of
    // pixels apart, plus a separate region elsewhere on the surface.
    let recent = [
        vec![
            Rect::new(100.0, 100.0, 200.0, 200.0),
            Rect::new(0.0, 0.0, 10.0, 10.0),
        ],
        vec![Rect::new(102.0, 100.0, 200.0, 200.0)],
    ];
    let mut rects = damage_rects(&recent, 1280.0, 480.0).expect("BUG: under the cap");
    rects.sort_by(|a, b| a.x.total_cmp(&b.x));
    let corners: Vec<(f32, f32, f32, f32)> = rects.into_iter().map(Into::into).collect();
    assert_eq!(
        corners,
        [(0.0, 0.0, 10.0, 10.0), (100.0, 100.0, 202.0, 200.0)],
        "the two hand rects merge; the disjoint one is left alone"
    );
}

#[test]
fn rects_overlapping_at_a_corner_stay_apart() {
    // A 10x10 overlap, under a bounding box twice the pair's area.
    let upper_left = Rect::new(400.0, 40.0, 210.0, 210.0);
    let lower_right = Rect::new(600.0, 240.0, 200.0, 200.0);
    let recent = [vec![upper_left, lower_right], Vec::new()];
    let mut rects = damage_rects(&recent, 1280.0, 480.0).expect("BUG: under the cap");
    rects.sort_by(|a, b| a.x.total_cmp(&b.x));
    let corners: Vec<(f32, f32, f32, f32)> = rects.into_iter().map(Into::into).collect();
    assert_eq!(corners, [upper_left.into(), lower_right.into()]);
}

#[test]
fn the_cap_is_measured_on_the_merged_area_not_the_double_count() {
    // Two walks of the same 35%-of-surface region: 70% counted separately,
    // 35% once merged — the difference decides whether tracking survives.
    let region = Rect::new(0.0, 0.0, 1280.0 * 0.35, 480.0);
    let recent = [vec![region], vec![region]];
    let merged: Vec<(f32, f32, f32, f32)> = damage_rects(&recent, 1280.0, 480.0)
        .expect("BUG: under the cap once merged")
        .into_iter()
        .map(Into::into)
        .collect();
    assert_eq!(
        merged,
        [region.into()],
        "a tree under the cap must not be pushed over it by its own history"
    );
}

/// A key for a layer the [`layered`] tree plans with.
fn key() -> crate::partition::static_layer::LayerKey {
    crate::partition::static_layer::LayerKey {
        size: (1280, 480),
        static_hash: crate::partition::StaticHash(1),
        layout: crate::partition::LayoutKey(0),
        assets: AssetGeneration::Unchanging,
        wording: (bmc_intl::Language::EN_GB, 0),
    }
}

fn layered() -> super::LayeredTree {
    use crate::partition::static_layer::{MissPolicy, StaticLayerCache};
    use crate::renderer::{LayerOwner, OverlayId};
    let mut layered = super::LayeredTree::new(StaticLayerCache::new(
        LayerOwner::Overlay(OverlayId::next()),
        MissPolicy::Release,
    ));
    *layered.damage_mut() = settled();
    layered
}

/// Finish `frame` as a walk that did `static_layer` and moved `dynamic_rects` reports it.
fn finish(
    layered: &mut super::LayeredTree,
    renderer: &mut dyn crate::renderer::Renderer,
    frame: &super::LayeredFrame,
    static_layer: StaticLayer,
    dynamic_rects: &[Rect],
) {
    let mut result = crate::tree::TreeResult {
        static_layer,
        dynamic_rects: dynamic_rects.to_vec(),
        ..crate::tree::TreeResult::default()
    };
    let _ = layered.finish_walk(renderer, frame, &mut result, AssetGeneration::Unchanging);
}

/// A walk that failed may have left its target half painted,
/// so no buffer holds what the history describes.
#[test]
fn a_failed_walk_owes_every_buffer() {
    let mut layered = layered();
    layered.fail();
    assert_eq!(layered.damage().owed_full_repaints(), EXPORT_BUFFERS);
}

/// A miss stops the layer, and a frame painting without one repaints in full.
#[test]
fn a_stopped_layer_keeps_no_target() {
    let mut renderer = crate::renderer::test_support::ShapingRecorder::default();
    let mut layered = layered();
    assert_eq!(
        layered.next_target(FrameSource::Replay, (1280, 480)),
        TargetContents::Preserved,
        "the fixture must be one a layered replay would keep"
    );
    layered.static_layer_mut().commit(
        &mut renderer,
        LayerPlan::Capture(key()),
        StaticLayer::Missed,
        None,
        AssetGeneration::Unchanging,
    );
    assert_eq!(
        layered.next_target(FrameSource::Replay, (1280, 480)),
        TargetContents::Cleared
    );
}

/// Once every buffer holds the captured layer,
/// a frame over a kept target scissors to what the last walks moved.
#[test]
fn a_frame_over_a_kept_target_scissors_to_the_last_walks() {
    let mut renderer =
        crate::renderer::test_support::ShapingRecorder::new(1280.0, 480.0).with_static_layers();
    let mut layered = layered();
    let moved = Rect::new(0.0, 0.0, 40.0, 40.0);
    let tree = || FrameTree {
        key: Some(key()),
        has_static_content: true,
        scrolling: false,
        fresh: false,
        patchable: false,
    };
    // A capture, then a full repaint that catches the other buffer up on it.
    for (target, walked) in [
        (
            TargetContents::Cleared,
            StaticLayer::Captured { empty: false },
        ),
        (TargetContents::Cleared, StaticLayer::Blitted),
    ] {
        let frame = layered.begin(&mut renderer, tree(), target, 1280.0, 480.0);
        finish(&mut layered, &mut renderer, &frame, walked, &[moved]);
    }
    let frame = layered.begin(
        &mut renderer,
        tree(),
        TargetContents::Preserved,
        1280.0,
        480.0,
    );
    assert!(
        matches!(frame.walk_target(), WalkTarget::Kept(damage) if damage == [moved]),
        "got {:?}",
        frame.walk_target()
    );
}

#[test]
fn known_damage_tells_nothing_moved_from_too_much_to_track() {
    assert_eq!(
        DamageHistory::settled(&[]).known_damage(100.0, 100.0),
        Some(Vec::new()),
        "nothing moved"
    );
    assert_eq!(
        DamageHistory::settled(&[Rect::new(0.0, 0.0, 100.0, 100.0)]).known_damage(100.0, 100.0),
        None,
        "the whole surface moved"
    );
}

#[test]
fn a_rewritten_layer_leaves_no_known_damage() {
    let mut history = DamageHistory::settled(&[]);
    history.walked(LayerCommit::Rewritten, true, &[]);
    assert_eq!(history.known_damage(100.0, 100.0), None);
}

#[test]
fn patched_rects_join_the_next_frames_damage() {
    let patch = Rect::new(10.0, 10.0, 20.0, 20.0);
    let mut history = DamageHistory::settled(&[]);
    history.walked(LayerCommit::Patched, true, &[]);
    history.patched(&[patch]);
    assert_eq!(
        history.known_damage(100.0, 100.0),
        Some(vec![patch]),
        "the buffer the patch did not paint is owed it"
    );
}

#[test]
fn a_kept_target_is_cleared_unless_the_plan_draws_over_a_tracked_history() {
    let mut renderer =
        crate::renderer::test_support::ShapingRecorder::new(1280.0, 480.0).with_static_layers();
    let mut layered = layered();
    let tree = || FrameTree {
        key: Some(key()),
        has_static_content: true,
        scrolling: false,
        fresh: false,
        patchable: false,
    };
    let frame = layered.begin(
        &mut renderer,
        tree(),
        TargetContents::Preserved,
        1280.0,
        480.0,
    );
    assert!(
        matches!(frame.walk_target(), WalkTarget::Cleared),
        "nothing is held to reuse yet"
    );
    assert_eq!(renderer.clears, 1, "a capture over a kept target clears it");
    finish(
        &mut layered,
        &mut renderer,
        &frame,
        StaticLayer::Captured { empty: false },
        &[],
    );
    let owed = layered.begin(
        &mut renderer,
        tree(),
        TargetContents::Preserved,
        1280.0,
        480.0,
    );
    assert!(
        matches!(owed.walk_target(), WalkTarget::Cleared),
        "the other buffer is owed the capture, so its pixels are no damage's"
    );
    assert_eq!(
        renderer.clears, 2,
        "a reuse over a buffer owed a repaint clears it"
    );
    *layered.damage_mut() = settled();
    let frame = layered.begin(
        &mut renderer,
        tree(),
        TargetContents::Preserved,
        1280.0,
        480.0,
    );
    assert!(
        matches!(frame.walk_target(), WalkTarget::Kept(_)),
        "the held layer is reused"
    );
    assert_eq!(renderer.clears, 2, "a reuse draws over what it kept");
    let _ = super::LayeredTree::begin_unlayered(&mut renderer, TargetContents::Preserved, true);
    assert_eq!(
        renderer.clears, 3,
        "an unlayered frame clears a kept target"
    );
}

/// A kept target no draw took still shows the frame before last, so settling asks for a clear,
/// and no buffer then holds what the history describes.
#[test]
fn settling_an_untaken_kept_target_owes_a_clear_and_every_buffer() {
    let mut layered = layered();
    layered.hold_target(TargetContents::Preserved);
    assert!(
        layered.settle(),
        "the kept target shows the frame before last"
    );
    assert_eq!(layered.damage().owed_full_repaints(), EXPORT_BUFFERS);
}

#[test]
fn settling_an_untaken_cleared_target_only_owes_every_buffer() {
    let mut layered = layered();
    layered.hold_target(TargetContents::Cleared);
    assert!(!layered.settle(), "a cleared target shows nothing stale");
    assert_eq!(layered.damage().owed_full_repaints(), EXPORT_BUFFERS);
}

/// The first draw takes what the host left; a later one plans against a cleared target,
/// and settling after a draw took the target leaves the history alone.
#[test]
fn a_held_target_is_taken_once() {
    let mut layered = layered();
    layered.hold_target(TargetContents::Preserved);
    assert_eq!(layered.take_target(), TargetContents::Preserved);
    assert_eq!(layered.take_target(), TargetContents::Cleared);
    assert!(!layered.settle(), "the draw that took the target owns it");
    assert_eq!(layered.damage().owed_full_repaints(), 0);
}
