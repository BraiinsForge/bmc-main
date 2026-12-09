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

use std::io::Cursor;

use bmc_field_schema::FileFormat;
use image::ImageDecoder as _;
use image::codecs::jpeg::JpegDecoder;

use super::UploadRefusal;

/// `bmc_render::MAX_DECODE_IMAGE_PIXELS`, the most a widget decodes at full size;
/// `bmc` does not link the renderer.
pub(crate) const MAX_UPLOAD_PIXELS: u64 = 4_194_304;

pub(crate) fn media_type(format: FileFormat) -> &'static str {
    match format {
        FileFormat::Image => "image/jpeg",
    }
}

pub(super) fn check(format: FileFormat, bytes: &[u8]) -> Result<(), UploadRefusal> {
    match format {
        FileFormat::Image => check_image(bytes),
    }
}

/// Runs on the header as stored, after the metadata segments were dropped.
/// EXIF, XMP and IPTC can each hold where a photo was taken,
/// so a header the decoder still finds any of them in is refused.
fn check_image(bytes: &[u8]) -> Result<(), UploadRefusal> {
    let mut decoder =
        JpegDecoder::new(Cursor::new(bytes)).map_err(|_| UploadRefusal::Unsupported)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_UPLOAD_PIXELS {
        return Err(UploadRefusal::TooManyPixels);
    }
    for metadata in [
        decoder.exif_metadata(),
        decoder.xmp_metadata(),
        decoder.iptc_metadata(),
    ] {
        match metadata {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return Err(UploadRefusal::Unsupported),
        }
    }
    Ok(())
}
