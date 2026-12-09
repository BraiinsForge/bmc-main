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

//! Drops the segments of a JPEG header that can carry metadata.
//!
//! Written here because the stripping crates take the whole file as one buffer,
//! up to 4 MiB per upload, while the device reads only the header.
//! Handed the header alone, img-parts takes the cut-off scan for a whole one,
//! so the rest of the file would still be spliced back by hand.
//! The decoders in the tree find these segments but do not say where they lie.

const MARKER: u8 = 0xff;
const SOI: u8 = 0xd8;
const SOS: u8 = 0xda;

/// A JPEG header up to its first scan, without the segments that can carry metadata.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stripped {
    /// What the stored file starts with.
    pub(super) head: Vec<u8>,
    /// Where the first scan starts in the upload; the stored file continues from there.
    pub(super) scan: usize,
}

impl Stripped {
    pub(super) fn removed_bytes(&self) -> usize {
        self.scan - self.head.len()
    }
}

/// `None` when the segments do not reach a scan within `header`.
pub(super) fn strip(header: &[u8]) -> Option<Stripped> {
    if header.get(..2)? != [MARKER, SOI] {
        return None;
    }
    let mut head = header.get(..2)?.to_vec();
    let mut at = 2;
    loop {
        let segment = at;
        if *header.get(at)? != MARKER {
            return None;
        }
        // Any number of fill bytes may precede a marker (ITU T.81, B.1.1.2).
        while *header.get(at + 1)? == MARKER {
            at += 1;
        }
        let marker = *header.get(at + 1)?;
        if marker == SOS {
            head.extend_from_slice(header.get(segment..at)?);
            return Some(Stripped { head, scan: at });
        }
        if !has_length(marker) {
            return None;
        }
        // The length counts its own two bytes, not the marker's.
        let length = usize::from(u16::from_be_bytes([
            *header.get(at + 2)?,
            *header.get(at + 3)?,
        ]));
        if length < 2 {
            return None;
        }
        let end = at + 2 + length;
        let bytes = header.get(segment..end)?;
        if !can_carry_metadata(marker) {
            head.extend_from_slice(bytes);
        }
        at = end;
    }
}

/// TEM, the restart markers, SOI and EOI stand without a length,
/// and none of them, nor a stuffed 0x00, belongs before the first scan.
fn has_length(marker: u8) -> bool {
    !matches!(marker, 0x00 | 0x01 | 0xd0..=0xd9)
}

/// Every comment, and every application segment
/// but JFIF (APP0) and Adobe's colour transform (APP14).
fn can_carry_metadata(marker: u8) -> bool {
    matches!(marker, 0xe1..=0xed | 0xef | 0xfe)
}

#[cfg(test)]
mod tests;
