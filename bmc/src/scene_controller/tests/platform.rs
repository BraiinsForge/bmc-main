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

//! The sizes the display offers a widget.

use bmc_widget_manifest::{ViewportShape, WidgetViewportConstraint};

use super::{deck_caps, fixture};
use crate::compositor::{DisplayShape, SlotGrid};
use crate::scene::{SlotSpan, WidgetPlacement, WidgetSize};
use crate::scene_controller::{PlatformDescriptor, bmc100_platform_descriptor, viewport_shape};
use crate::widget::ViewportDescriptor;

fn exactly(shape: ViewportShape, width: u32, height: u32) -> Vec<WidgetViewportConstraint> {
    vec![WidgetViewportConstraint {
        viewport_shape: shape,
        min_width: Some(width),
        max_width: Some(width),
        min_height: Some(height),
        max_height: Some(height),
        min_dpi: None,
        max_dpi: None,
    }]
}

fn round_display() -> crate::compositor::HardwareCapabilities {
    let mut caps = deck_caps(None);
    caps.display.shape = DisplayShape::Round;
    caps.display.width = 480;
    caps.display.height = 480;
    caps
}

#[test]
fn full_size_takes_the_whole_display() {
    let descriptor = bmc100_platform_descriptor()
        .descriptor_for_placement(&WidgetPlacement::Fullscreen)
        .expect("BUG: full size has a viewport");
    assert_eq!((descriptor.width, descriptor.height), (1_280, 480));
}

#[test]
fn large_takes_two_slots_across_and_two_down() {
    let descriptor = bmc100_platform_descriptor()
        .descriptor_for_placement(&WidgetPlacement::from(WidgetSize::Large))
        .expect("BUG: large has a viewport");
    assert_eq!((descriptor.width, descriptor.height), (638, 480));
}

#[test]
fn a_span_no_size_names_has_no_viewport() {
    let span = WidgetPlacement::SlotSpan(SlotSpan {
        columns: 3,
        rows: 1,
    });
    assert_eq!(
        bmc100_platform_descriptor().descriptor_for_placement(&span),
        None
    );
}

#[test]
fn a_widget_offers_the_sizes_its_viewports_fit() {
    assert_eq!(
        bmc100_platform_descriptor().supported_sizes(&exactly(
            ViewportShape::Rectangular,
            638,
            480
        )),
        [WidgetSize::Large]
    );
}

#[test]
fn a_slot_size_needs_its_viewport_matched_exactly() {
    let mut constraints = exactly(ViewportShape::Rectangular, 638, 480);
    constraints[0].min_dpi = Some(2);
    constraints[0].max_dpi = Some(2);
    assert_eq!(
        bmc100_platform_descriptor().supported_sizes(&constraints),
        []
    );
}

#[test]
fn full_size_follows_the_display() {
    let platform = PlatformDescriptor::from(&round_display());
    assert_eq!(
        platform.supported_sizes(&exactly(ViewportShape::Round, 480, 480)),
        [WidgetSize::Full]
    );
}

#[test]
fn a_display_without_a_slot_grid_offers_full_size_only() {
    let platform = PlatformDescriptor::from(&deck_caps(None));
    let small = platform.descriptor_for_placement(&WidgetPlacement::from(WidgetSize::Small));
    assert_eq!(small, None::<ViewportDescriptor>);
}

#[test]
fn a_display_with_a_slot_grid_offers_its_slots() {
    let platform = PlatformDescriptor::from(&deck_caps(Some(SlotGrid {
        columns: 4,
        rows: 2,
    })));
    let small = platform.descriptor_for_placement(&WidgetPlacement::from(WidgetSize::Small));
    assert!(
        small.is_some(),
        "a slot grid gives the slot sizes a viewport"
    );
}

#[test]
fn a_round_display_gives_round_viewports() {
    assert_eq!(viewport_shape(&round_display()), ViewportShape::Round);
}

#[test]
fn a_rectangular_display_gives_rectangular_viewports() {
    assert_eq!(viewport_shape(&deck_caps(None)), ViewportShape::Rectangular);
}

#[tokio::test(start_paused = true)]
async fn an_installed_widget_lists_the_sizes_it_fits() {
    let (_temp, fixture) = fixture().await;

    let sizes: Vec<_> = fixture
        .scenes
        .installed_widgets()
        .into_iter()
        .filter(|widget| widget.uid == fixture.widget_uid)
        .map(|widget| widget.sizes)
        .collect();

    assert_eq!(sizes, [vec![WidgetSize::Small, WidgetSize::Full]]);
    fixture.coordinator.shutdown_widget_manager().await;
}

#[test]
fn a_display_without_a_slot_grid_has_no_combined_scenes() {
    assert_eq!(
        crate::scene_controller::require_slot_grid(&deck_caps(None)),
        Err(crate::scene_controller::SceneError::NoSlotGrid)
    );
}

#[test]
fn a_display_with_a_slot_grid_has_combined_scenes() {
    let grid = SlotGrid {
        columns: 4,
        rows: 2,
    };

    assert_eq!(
        crate::scene_controller::require_slot_grid(&deck_caps(Some(grid))),
        Ok(())
    );
}
