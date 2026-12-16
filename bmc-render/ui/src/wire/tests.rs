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

use super::{ReadError, Reader, Writer};

#[test]
fn each_number_is_written_little_endian_and_read_back() {
    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    out.u8(0x01);
    out.i8(-3);
    out.u16(0x0203);
    out.u32(0x0405_0607);
    out.i64(-2);
    out.f32(1.0);
    out.f64(-2.0);
    assert_eq!(out.overflow(), None);

    assert_eq!(
        bytes,
        [
            &[0x01][..],
            &[0xfd],
            &[0x03, 0x02],
            &[0x07, 0x06, 0x05, 0x04],
            &[0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
            &[0x00, 0x00, 0x80, 0x3f],
            &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0],
        ]
        .concat()
    );

    let mut bytes = Reader::new(&bytes);
    assert_eq!(bytes.u8(), Ok(0x01));
    assert_eq!(bytes.i8(), Ok(-3));
    assert_eq!(bytes.u16(), Ok(0x0203));
    assert_eq!(bytes.u32(), Ok(0x0405_0607));
    assert_eq!(bytes.i64(), Ok(-2));
    assert_eq!(bytes.f32(), Ok(1.0));
    assert_eq!(bytes.f64(), Ok(-2.0));
    assert_eq!(bytes.remaining(), 0);
}

#[test]
fn text_goes_under_a_u16_length_and_comes_back() {
    let mut bytes = Vec::new();
    Writer::new(&mut bytes).str("km", "BUG: two bytes fit a u16");
    assert_eq!(bytes, [2, 0, b'k', b'm']);

    let mut bytes = Reader::new(&bytes);
    assert_eq!(bytes.prefixed_string().as_deref(), Ok("km"));
    assert_eq!(bytes.pos(), 4);
}

#[test]
fn short_text_goes_under_a_length_byte_and_comes_back() {
    let longest = "x".repeat(usize::from(u8::MAX));

    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    out.str_u8("km", "BUG: two bytes fit a length byte");
    out.str_u8(&longest, "BUG: the longest short text fits");
    assert_eq!(out.overflow(), None);
    assert_eq!(bytes[..4], [2, b'k', b'm', u8::MAX]);

    let mut bytes = Reader::new(&bytes);
    assert_eq!(bytes.prefixed_string_u8().as_deref(), Ok("km"));
    assert_eq!(bytes.prefixed_string_u8(), Ok(longest.clone()));
    assert_eq!(bytes.remaining(), 0);

    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    out.str_u8(&"x".repeat(longest.len() + 1), "too long for a length byte");
    assert_eq!(out.overflow(), Some("too long for a length byte"));
}

#[test]
fn a_count_past_its_prefix_is_named_once_and_first() {
    let past_u8 = usize::from(u8::MAX) + 1;
    let past_u16 = usize::from(u16::MAX) + 1;

    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    out.count_u8(usize::from(u8::MAX), "the last count a byte holds");
    out.count_u16(usize::from(u16::MAX), "the last count a u16 holds");
    assert_eq!(out.overflow(), None);

    out.count_u8(past_u8, "too many for a byte");
    out.count_u16(past_u16, "too many for a u16");
    assert_eq!(out.overflow(), Some("too many for a byte"));

    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    out.count_u16(past_u16, "too many for a u16");
    assert_eq!(out.overflow(), Some("too many for a u16"));
}

#[test]
fn bytes_cut_short_are_refused_with_the_offset_they_were_missed_at() {
    let bytes = [9, 3, 0, b'k', b'm'];

    let mut text = Reader::new(&bytes);
    assert_eq!(text.u8(), Ok(9));
    assert_eq!(
        text.prefixed_string(),
        Err(ReadError::Truncated { at: 3 }),
        "the length reads, the three bytes it names do not"
    );

    let mut number = Reader::new(&bytes);
    assert_eq!(number.u32(), Ok(u32::from_le_bytes([9, 3, 0, b'k'])));
    assert_eq!(number.u16(), Err(ReadError::Truncated { at: 4 }));
    assert_eq!(number.pos(), 4, "a refused number takes nothing");
}

#[test]
fn text_that_is_not_utf8_is_refused_where_it_starts() {
    let bytes = [1, 0, 0xff];
    assert_eq!(
        Reader::new(&bytes).prefixed_string(),
        Err(ReadError::InvalidUtf8 { at: 2 })
    );
}

#[test]
fn short_text_is_refused_as_text_under_a_u16_is() {
    assert_eq!(
        Reader::new(&[3, b'k', b'm']).prefixed_string_u8(),
        Err(ReadError::Truncated { at: 1 })
    );
    assert_eq!(
        Reader::new(&[1, 0xff]).prefixed_string_u8(),
        Err(ReadError::InvalidUtf8 { at: 1 })
    );
}

#[test]
fn no_text_is_a_length_of_nothing() {
    let mut bytes = Vec::new();
    Writer::new(&mut bytes).str_u8("", "BUG: nothing fits a length byte");
    assert_eq!(bytes, [0]);

    let mut bytes = Reader::new(&bytes);
    assert_eq!(bytes.prefixed_string_u8().as_deref(), Ok(""));
    assert_eq!(bytes.remaining(), 0);
}
