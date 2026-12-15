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

//! Corner radii. Constants rather than theme values: the QR card's concentric radii
//! and the list group's corners are laid out around them.

/// The large rounding, of controls and groups.
pub const RADIUS_LARGE: f32 = 20.0;

/// The small rounding, where grouped rows meet.
pub const RADIUS_SMALL: f32 = 6.0;

/// The extra-large rounding, of a dialog's panel.
pub const RADIUS_EXTRA_LARGE: f32 = 28.0;

/// The radius that turns a rectangle `height` tall into a pill.
#[must_use]
pub fn pill(height: f32) -> f32 {
    height / 2.0
}

/// The corner radii of a rounded rectangle:
/// one for the two top corners, one for the two bottom ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub top: f32,
    pub bottom: f32,
}

impl Radii {
    /// Creates `Radii` rounding all four corners by `radius`.
    #[must_use]
    pub const fn new(radius: f32) -> Self {
        Self {
            top: radius,
            bottom: radius,
        }
    }

    /// The top and bottom radii, each at most half the shorter side of a `width` × `height` shape.
    pub(crate) fn within(self, width: f32, height: f32) -> (f32, f32) {
        let roundest = width.min(height) / 2.0;
        (self.top.min(roundest), self.bottom.min(roundest))
    }
}
