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

use super::{Stripped, strip};

const SOI: [u8; 2] = [0xff, 0xd8];
const SCAN: [u8; 6] = [0xff, 0xda, 0x00, 0x02, 0x12, 0x34];

fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(body.len() + 2).expect("BUG: a test segment fits a length");
    [&[0xff, marker][..], &length.to_be_bytes(), body].concat()
}

fn jfif() -> Vec<u8> {
    segment(0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0")
}

fn quantisation() -> Vec<u8> {
    segment(0xdb, &[0; 65])
}

#[test]
fn every_segment_that_can_carry_metadata_is_dropped_and_the_decoders_are_kept() {
    let adobe = segment(0xee, b"Adobe\0\x64\0\0\0\0\x01");
    let header = [
        &SOI[..],
        &jfif(),
        &segment(0xe1, b"Exif\0\0II*\0"),
        &segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta/>"),
        &segment(0xe2, b"ICC_PROFILE\0\x01\x01"),
        &segment(0xe5, b"no prefix a decoder knows"),
        &segment(0xed, b"Photoshop 3.0\08BIM"),
        &segment(0xef, b"vendor"),
        &segment(0xfe, b"taken at home"),
        &adobe,
        &quantisation(),
        &SCAN,
    ]
    .concat();

    let stripped = strip(&header).expect("a well-formed header reaches its scan");

    assert_eq!(
        stripped,
        Stripped {
            head: [&SOI[..], &jfif(), &adobe, &quantisation()].concat(),
            scan: header.len() - SCAN.len(),
        },
        "an unknown application segment can hold a location as well as a known one; \
         JFIF and Adobe's colour transform change how the picture decodes"
    );
}

#[test]
fn fill_bytes_go_with_the_marker_they_precede() {
    let header = [
        &SOI[..],
        &[0xff, 0xff],
        &segment(0xfe, b"taken at home"),
        &[0xff],
        &quantisation(),
        &SCAN,
    ]
    .concat();

    let stripped = strip(&header).expect("fill bytes are allowed before any marker");

    assert_eq!(
        stripped.head,
        [&SOI[..], &[0xff], &quantisation()].concat(),
        "a walk that took a fill byte for a marker would lose its place in the segments"
    );
}

#[test]
fn a_header_the_walk_cannot_follow_to_its_scan_is_not_stripped() {
    let cases = [
        (
            "a PNG signature where the start marker belongs",
            [&b"\x89P"[..], &quantisation(), &SCAN].concat(),
        ),
        (
            "a segment running past the header read",
            [&SOI[..], &quantisation()[..20]].concat(),
        ),
        (
            "a length too short to count itself",
            [&SOI[..], &[0xff, 0xfe, 0x00, 0x01], &SCAN].concat(),
        ),
        (
            "a restart marker before any scan, though what follows reads as a length",
            [&SOI[..], &[0xff, 0xd0, 0x00, 0x02], &SCAN].concat(),
        ),
        (
            "bytes where a marker belongs",
            [&SOI[..], &[0x00], &SCAN].concat(),
        ),
    ];
    for (name, header) in cases {
        assert_eq!(strip(&header), None, "{name}");
    }
}
