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

//! Fitting a photo to the widget viewport.

use crate::Sizing;

/// Where to draw a picture, in viewport pixels; it may reach past the edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Cover-fit a picture of `aspect` (`w / h`) into a `width`×`height` viewport:
/// scale it until both sides reach the edges, and centre the overflow.
#[must_use]
pub fn cover(aspect: f32, width: f32, height: f32) -> DrawRect {
    if aspect >= width / height {
        let scaled_width = height * aspect;
        DrawRect {
            x: (width - scaled_width) / 2.0,
            y: 0.0,
            width: scaled_width,
            height,
        }
    } else {
        let scaled_height = width / aspect;
        DrawRect {
            x: 0.0,
            y: (height - scaled_height) / 2.0,
            width,
            height: scaled_height,
        }
    }
}

/// Contain-fit a picture of `aspect` into a `width`×`height` viewport:
/// scale it until one side reaches the edges, and centre it along the other.
#[must_use]
pub fn contain(aspect: f32, width: f32, height: f32) -> DrawRect {
    if aspect >= width / height {
        let scaled_height = width / aspect;
        DrawRect {
            x: 0.0,
            y: (height - scaled_height) / 2.0,
            width,
            height: scaled_height,
        }
    } else {
        let scaled_width = height * aspect;
        DrawRect {
            x: (width - scaled_width) / 2.0,
            y: 0.0,
            width: scaled_width,
            height,
        }
    }
}

/// Fit a picture of `aspect` into `rect` as `sizing` asks.
#[must_use]
pub fn place(sizing: Sizing, aspect: f32, rect: DrawRect) -> DrawRect {
    let fitted = match sizing {
        Sizing::Contain => contain(aspect, rect.width, rect.height),
        Sizing::Cover => cover(aspect, rect.width, rect.height),
    };
    DrawRect {
        x: rect.x + fitted.x,
        y: rect.y + fitted.y,
        ..fitted
    }
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::{DrawRect, contain, cover};

    const PHOTO_ASPECT: f32 = 1280.0 / 480.0;

    fn assert_close(actual: DrawRect, expected: DrawRect) {
        let fields = [
            (actual.x, expected.x),
            (actual.y, expected.y),
            (actual.width, expected.width),
            (actual.height, expected.height),
        ];
        assert!(
            fields.iter().all(|(a, e)| (a - e).abs() < 0.01),
            "{actual:?} is not {expected:?}"
        );
    }

    #[wasm_test]
    fn wide_viewport_crops_top_and_bottom_evenly() {
        assert_close(
            cover(PHOTO_ASPECT, 1280.0, 400.0),
            DrawRect {
                x: 0.0,
                y: -40.0,
                width: 1280.0,
                height: 480.0,
            },
        );
    }

    #[wasm_test]
    fn narrow_viewport_crops_both_sides_evenly() {
        assert_close(
            cover(PHOTO_ASPECT, 320.0, 240.0),
            DrawRect {
                x: -160.0,
                y: 0.0,
                width: 640.0,
                height: 240.0,
            },
        );
    }

    #[wasm_test]
    fn full_deck_viewport_shows_the_whole_photo() {
        assert_close(
            cover(PHOTO_ASPECT, 1280.0, 480.0),
            DrawRect {
                x: 0.0,
                y: 0.0,
                width: 1280.0,
                height: 480.0,
            },
        );
    }

    #[wasm_test]
    fn portrait_photo_in_the_full_viewport_crops_top_and_bottom() {
        assert_close(
            cover(3.0 / 4.0, 1280.0, 480.0),
            DrawRect {
                x: 0.0,
                y: -613.33,
                width: 1280.0,
                height: 1706.67,
            },
        );
    }

    #[wasm_test]
    fn panorama_in_the_small_viewport_crops_both_sides() {
        assert_close(
            cover(3.0, 317.0, 238.0),
            DrawRect {
                x: -198.5,
                y: 0.0,
                width: 714.0,
                height: 238.0,
            },
        );
    }

    #[wasm_test]
    fn contained_panorama_leaves_even_bands_above_and_below() {
        assert_close(
            contain(3.0, 638.0, 480.0),
            DrawRect {
                x: 0.0,
                y: 133.67,
                width: 638.0,
                height: 212.67,
            },
        );
    }

    #[wasm_test]
    fn contained_portrait_leaves_even_bands_at_the_sides() {
        assert_close(
            contain(3.0 / 4.0, 1280.0, 480.0),
            DrawRect {
                x: 460.0,
                y: 0.0,
                width: 360.0,
                height: 480.0,
            },
        );
    }

    #[wasm_test]
    fn contained_photo_of_the_viewports_shape_fills_it() {
        assert_close(
            contain(PHOTO_ASPECT, 1280.0, 480.0),
            DrawRect {
                x: 0.0,
                y: 0.0,
                width: 1280.0,
                height: 480.0,
            },
        );
    }
}
