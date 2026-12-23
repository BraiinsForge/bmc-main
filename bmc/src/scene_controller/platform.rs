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

//! What the display offers a widget: the sizes it can be placed at, and the viewport each gives it.

use bmc_platform::HardwareCapabilities;
use bmc_widget_manifest::{ViewportShape, WidgetViewportConstraint};

use crate::compositor::DisplayShape;
use crate::scene::{WidgetPlacement, WidgetSize};
use crate::widget::{ViewportDescriptor, slot_span_descriptor};

/// The viewport each size gives a widget on this device.
pub(crate) struct PlatformDescriptor {
    fullscreen: ViewportDescriptor,
    /// Empty where the display has no slot grid.
    slot_sizes: Vec<(WidgetSize, ViewportDescriptor)>,
}

impl PlatformDescriptor {
    /// `None` for a slot span this device has no viewport for.
    pub(crate) fn descriptor_for_placement(
        &self,
        placement: &WidgetPlacement,
    ) -> Option<ViewportDescriptor> {
        match WidgetSize::try_from(placement).ok()? {
            WidgetSize::Full => Some(self.fullscreen),
            size @ (WidgetSize::Small | WidgetSize::Medium | WidgetSize::Large) => self
                .slot_sizes
                .iter()
                .find_map(|&(slot_size, descriptor)| (slot_size == size).then_some(descriptor)),
        }
    }

    /// The sizes a widget declaring `constraints` can be placed at, smallest first.
    pub(crate) fn supported_sizes(
        &self,
        constraints: &[WidgetViewportConstraint],
    ) -> Vec<WidgetSize> {
        let fits =
            |descriptor: &ViewportDescriptor| constraints.iter().any(|c| descriptor.matched_by(c));
        self.slot_sizes
            .iter()
            .filter_map(|(size, descriptor)| fits(descriptor).then_some(*size))
            .chain(fits(&self.fullscreen).then_some(WidgetSize::Full))
            .collect()
    }
}

impl From<&HardwareCapabilities> for PlatformDescriptor {
    fn from(caps: &HardwareCapabilities) -> Self {
        let fullscreen = ViewportDescriptor {
            viewport_shape: viewport_shape(caps),
            width: caps.display.width,
            height: caps.display.height,
            dpi: caps.display.dpi,
        };
        let slot_sizes = if caps.slot_grid.is_some() {
            [WidgetSize::Small, WidgetSize::Medium, WidgetSize::Large]
                .into_iter()
                .map(|size| {
                    let WidgetPlacement::SlotSpan(span) = WidgetPlacement::from(size) else {
                        unreachable!("BUG: a slot size spans slots");
                    };
                    let descriptor = slot_span_descriptor(span.columns, span.rows)
                        .expect("BUG: every slot size has a viewport");
                    (size, descriptor)
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            fullscreen,
            slot_sizes,
        }
    }
}

/// The shape of the viewport a widget gets on `caps`' display.
pub(crate) fn viewport_shape(caps: &HardwareCapabilities) -> ViewportShape {
    match caps.display.shape {
        DisplayShape::Rectangular => ViewportShape::Rectangular,
        DisplayShape::Round => ViewportShape::Round,
    }
}

#[cfg(test)]
pub(crate) fn bmc100_platform_descriptor() -> PlatformDescriptor {
    PlatformDescriptor::from(
        &bmc_platform::HardwareProfile::for_product(bmc_platform::Product::Bmc100).capabilities(),
    )
}
