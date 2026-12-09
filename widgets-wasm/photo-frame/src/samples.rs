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

//! The capture fixtures' photos, standing in for the operator's uploads in the gallery.

use std::num::NonZeroUsize;

use bmc_wasm_sdk::*;

use crate::Sizing;
use crate::fit::{self, DrawRect};

/// A bitmap carries no pixel size, so each photo's sits beside it.
pub struct Photo {
    pub bitmap: Bitmap,
    pub width: usize,
    pub height: usize,
}

impl Photo {
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "photo sides are a few thousand pixels, exact in f32"
    )]
    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height as f32
    }

    /// Fit into `rect` as the host fits a decoded photo to the widget.
    #[must_use]
    pub fn draw(&self, sizing: Sizing, rect: DrawRect) -> Draw {
        let photo = fit::place(sizing, self.aspect(), rect);
        Draw::bitmap(photo.x, photo.y, photo.width, photo.height, &self.bitmap)
    }
}

const PHOTO_COUNT: usize = 3;

pub const COUNT: NonZeroUsize =
    NonZeroUsize::new(PHOTO_COUNT).expect("BUG: the sample set is not empty");

pub static PHOTOS: [Photo; PHOTO_COUNT] = [
    Photo {
        bitmap: include_bitmap!("capture/files/01-panorama.jpg"),
        width: 1800,
        height: 600,
    },
    Photo {
        bitmap: include_bitmap!("capture/files/02-landscape.jpg"),
        width: 1280,
        height: 960,
    },
    Photo {
        bitmap: include_bitmap!("capture/files/03-portrait.jpg"),
        width: 720,
        height: 960,
    },
];

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::{PHOTO_COUNT, PHOTOS};

    const HEADER_BYTES: usize = 1024;

    const fn header_prefix(file: &[u8]) -> [u8; HEADER_BYTES] {
        *file
            .first_chunk::<HEADER_BYTES>()
            .expect("BUG: a photo is longer than its header prefix")
    }

    macro_rules! header {
        ($file:literal) => {
            (
                $file,
                header_prefix(include_bytes!(concat!("../capture/files/", $file))),
            )
        };
    }

    // A prefix, not the whole file:
    // packaging refuses a module that holds a whole asset payload in linear memory.
    const HEADERS: [(&str, [u8; HEADER_BYTES]); PHOTO_COUNT] = [
        header!("01-panorama.jpg"),
        header!("02-landscape.jpg"),
        header!("03-portrait.jpg"),
    ];

    // A replaced or re-scaled asset must not silently skew the fit.
    #[wasm_test]
    fn recorded_sizes_match_the_jpeg_headers() {
        for (photo, (file, header)) in PHOTOS.iter().zip(HEADERS) {
            assert!(
                photo.bitmap.name.ends_with(file),
                "{} is paired with the header of {file}",
                photo.bitmap.name
            );
            let size = imagesize::blob_size(&header).unwrap_or_else(|error| {
                panic!(
                    "BUG: {}'s size marker sits in its first {HEADER_BYTES} bytes: {error}",
                    photo.bitmap.name
                )
            });
            assert_eq!(
                (photo.width, photo.height),
                (size.width, size.height),
                "{}",
                photo.bitmap.name
            );
        }
    }
}
