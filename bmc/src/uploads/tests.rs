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

use std::fs::File;
use std::io::Cursor;
use std::time::{Duration, SystemTime};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder as _, ImageFormat, RgbImage};
use tempfile::TempDir;

use super::*;

/// A TIFF header with an empty IFD: the smallest EXIF block a phone could leave.
const MINIMAL_EXIF: &[u8] = b"II*\0\x08\0\0\0\0\0";

fn hash(digit: char) -> FileHash {
    FileHash::parse(&digit.to_string().repeat(64)).expect("BUG: 64 hex digits are a hash")
}

fn jpeg(width: u32, height: u32, exif: Option<&[u8]>) -> Vec<u8> {
    let image = RgbImage::new(width, height);
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new(&mut bytes);
    if let Some(exif) = exif {
        encoder
            .set_exif_metadata(exif.to_vec())
            .expect("BUG: the JPEG encoder writes EXIF");
    }
    encoder
        .write_image(image.as_raw(), width, height, ExtendedColorType::Rgb8)
        .expect("BUG: an in-memory JPEG encodes");
    bytes
}

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(RgbImage::new(4, 4))
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("BUG: an in-memory PNG encodes");
    bytes
}

fn store_in(dir: &TempDir, budget_bytes: u64) -> UploadStore {
    UploadStore::new(dir.path().join("uploads"), budget_bytes)
}

/// Stores `bytes` as an upload that arrived whole.
fn store_bytes(store: &UploadStore, hash: &FileHash, bytes: &[u8]) -> Result<(), StoreError> {
    fs::create_dir_all(&store.dir).expect("BUG: create the store dir");
    let part = store.new_part(hash);
    fs::write(&part, bytes).expect("BUG: stage an upload");
    let stored = store.store(hash, FileFormat::Image, &part);
    remove_partial(&part);
    stored
}

fn entries(dir: &TempDir) -> usize {
    std::fs::read_dir(dir.path().join("uploads"))
        .map(Iterator::count)
        .unwrap_or_default()
}

#[test]
fn a_stored_picture_is_kept_under_its_hash_and_leaves_no_partial_file() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store_in(&dir, UPLOADS_BUDGET_BYTES);
    let picture = jpeg(8, 8, None);

    store_bytes(&store, &hash('a'), &picture).expect("a JPEG without EXIF is stored");

    assert_eq!(
        std::fs::read(store.path_of(&hash('a'))).expect("stored file"),
        picture
    );
    assert_eq!(
        entries(&dir),
        1,
        "the partial file must be renamed, not copied"
    );
}

#[test]
fn a_second_upload_of_a_hash_keeps_the_first_file_and_restarts_its_age() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store_in(&dir, UPLOADS_BUDGET_BYTES);
    let picture = jpeg(8, 8, None);
    store_bytes(&store, &hash('a'), &picture).expect("first upload");
    let old = SystemTime::UNIX_EPOCH + Duration::from_hours(24);
    File::options()
        .write(true)
        .open(store.path_of(&hash('a')))
        .and_then(|file| file.set_modified(old))
        .expect("BUG: age the stored file");

    // Not a JPEG: a re-upload is not checked, only acknowledged.
    store_bytes(&store, &hash('a'), b"other bytes").expect("a re-upload is acknowledged");

    let path = store.path_of(&hash('a'));
    assert_eq!(std::fs::read(&path).expect("stored file"), picture);
    let modified = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .expect("mtime");
    assert!(
        modified > old,
        "a re-upload must restart the collector's 24 h grace"
    );
}

#[test]
fn an_upload_is_stored_without_its_exif_and_otherwise_byte_for_byte() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store_in(&dir, UPLOADS_BUDGET_BYTES);

    // A real upload runs past the header read; the end marker leaves the padding inert.
    let past_header = vec![0x5a; usize::try_from(FILE_HEADER_BYTES).expect("BUG: 64 KiB")];
    let upload = [jpeg(8, 8, Some(MINIMAL_EXIF)), past_header.clone()].concat();

    store_bytes(&store, &hash('a'), &upload).expect("the EXIF is dropped, not the picture");

    assert_eq!(
        std::fs::read(store.path_of(&hash('a'))).expect("stored file"),
        [jpeg(8, 8, None), past_header].concat(),
        "EXIF can carry where a photo was taken, and a widget reads the stored bytes"
    );
    assert_eq!(entries(&dir), 1, "the stored file and nothing beside it");
}

#[test]
fn only_a_jpeg_within_both_caps_is_stored() {
    // The check reads only the header, so the padding past the end marker is inert.
    let mut at_size_cap = jpeg(8, 8, None);
    at_size_cap.resize(MAX_UPLOAD_BYTES, 0);
    let cases = [
        ("at the widget decode cap", jpeg(2048, 2048, None), Ok(())),
        (
            "one row past the widget decode cap",
            jpeg(2048, 2049, None),
            Err(UploadRefusal::TooManyPixels),
        ),
        ("a PNG", png(), Err(UploadRefusal::Unsupported)),
        ("exactly the size cap", at_size_cap, Ok(())),
        (
            "one byte over the size cap",
            vec![0; MAX_UPLOAD_BYTES + 1],
            Err(UploadRefusal::TooLarge),
        ),
    ];
    for (name, body, expected) in cases {
        let dir = TempDir::new().expect("BUG: temp dir");
        let store = store_in(&dir, UPLOADS_BUDGET_BYTES);

        let outcome = store_bytes(&store, &hash('a'), &body).map_err(|error| match error {
            StoreError::Refused(refusal) => refusal,
            StoreError::Aborted | StoreError::Io(_) => panic!("{name}: {error}"),
        });

        assert_eq!(outcome, expected, "{name}");
        if expected.is_err() {
            assert_eq!(entries(&dir), 0, "{name}: a refused upload is not stored");
        }
    }
}

#[test]
fn an_upload_past_the_budget_is_refused_and_keeps_the_stored_files() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let first = jpeg(8, 8, None);
    let second = jpeg(16, 16, None);
    let budget = u64::try_from(first.len() + second.len() - 1).expect("BUG: small sizes");
    let store = store_in(&dir, budget);
    store_bytes(&store, &hash('a'), &first).expect("first upload fits");

    let outcome = store_bytes(&store, &hash('b'), &second);

    assert!(
        matches!(outcome, Err(StoreError::Refused(UploadRefusal::NoSpace))),
        "{outcome:?}"
    );
    assert!(store.path_of(&hash('a')).exists());
    assert_eq!(entries(&dir), 1, "a refused upload is not stored");
}

#[test]
fn an_upload_is_held_to_the_budget_at_its_size_once_stripped() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let stripped = jpeg(8, 8, None);
    let store = store_in(
        &dir,
        u64::try_from(stripped.len()).expect("BUG: a small size"),
    );

    let outcome = store_bytes(&store, &hash('a'), &jpeg(8, 8, Some(MINIMAL_EXIF)));

    assert!(
        outcome.is_ok(),
        "the dropped EXIF never takes room in the store: {outcome:?}"
    );
}

#[test]
fn an_upload_within_the_budget_that_would_eat_into_the_disk_reserve_is_refused() {
    let dir = TempDir::new().expect("BUG: temp dir");
    let store = store_in(&dir, UPLOADS_BUDGET_BYTES).with_reserve(u64::MAX);

    let outcome = store_bytes(&store, &hash('a'), &jpeg(8, 8, None));

    assert!(
        matches!(outcome, Err(StoreError::Refused(UploadRefusal::NoSpace))),
        "{outcome:?}"
    );
    assert_eq!(entries(&dir), 0, "a refused upload is not stored");
}

#[test]
fn a_header_the_strip_left_metadata_in_is_refused() {
    let picture = jpeg(8, 8, None);
    let cases: [(&str, u8, &[u8]); 2] = [
        ("XMP", 0xe1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta/>"),
        ("IPTC", 0xed, b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\0"),
    ];
    for (name, marker, body) in cases {
        let length = u16::try_from(body.len() + 2).expect("BUG: a test segment fits a length");
        let carrying = [
            &picture[..2],
            &[0xff, marker],
            &length.to_be_bytes(),
            body,
            &picture[2..],
        ]
        .concat();

        assert_eq!(
            format::check(FileFormat::Image, &carrying),
            Err(UploadRefusal::Unsupported),
            "{name} can hold where a photo was taken; the decoder's own reading is the last guard"
        );
    }
}
