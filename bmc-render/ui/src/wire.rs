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

//! Little-endian primitives shared by the wire codecs.
//!
//! [`Writer`] and [`Reader`] carry a format of any length:
//! the writer appends and remembers the first count or length past its prefix,
//! the reader refuses bytes cut short and says where.

use core::fmt;

use crate::colors::Color;

/// Appends a format's bytes to a buffer.
#[derive(Debug)]
pub struct Writer<'a> {
    pub(crate) out: &'a mut Vec<u8>,
    overflow: Option<&'static str>,
}

impl<'a> Writer<'a> {
    #[must_use]
    pub fn new(out: &'a mut Vec<u8>) -> Self {
        Self {
            out,
            overflow: None,
        }
    }

    /// The name given for the first value that did not fit its byte width.
    /// What was written is then no format at all, and is the caller's to discard.
    #[must_use]
    pub fn overflow(&self) -> Option<&'static str> {
        self.overflow
    }

    /// A u16 count or length; `too_many` names the overflow if `n` does not fit.
    pub fn count_u16(&mut self, n: usize, too_many: &'static str) {
        let v = u16::try_from(n).unwrap_or_else(|_| {
            self.overflow.get_or_insert(too_many);
            u16::MAX
        });
        self.u16(v);
    }

    /// A u8 count or index; `too_many` names the overflow if `n` does not fit.
    pub fn count_u8(&mut self, n: usize, too_many: &'static str) {
        let v = u8::try_from(n).unwrap_or_else(|_| {
            self.overflow.get_or_insert(too_many);
            u8::MAX
        });
        self.u8(v);
    }

    /// An i8; `out_of_range` names the overflow if `n` does not fit.
    pub fn small_i8(&mut self, n: isize, out_of_range: &'static str) {
        let v = i8::try_from(n).unwrap_or_else(|_| {
            self.overflow.get_or_insert(out_of_range);
            i8::MAX
        });
        self.i8(v);
    }

    pub fn u8(&mut self, v: u8) {
        self.out.push(v);
    }

    pub fn i8(&mut self, v: i8) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u16(&mut self, v: u16) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn i64(&mut self, v: i64) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn f32(&mut self, v: f32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn f64(&mut self, v: f64) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    /// A u16 length prefix, then the bytes; `too_long` names a string past u16.
    pub fn str(&mut self, s: &str, too_long: &'static str) {
        let bytes = s.as_bytes();
        self.count_u16(bytes.len(), too_long);
        self.bytes(bytes);
    }

    /// A u8 length prefix, then the bytes; `too_long` names a string past u8.
    pub fn str_u8(&mut self, s: &str, too_long: &'static str) {
        let bytes = s.as_bytes();
        self.count_u8(bytes.len(), too_long);
        self.bytes(bytes);
    }
}

/// Why bytes are not what a [`Reader`] was asked for. `at` is the offset it refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    Truncated { at: usize },
    InvalidUtf8 { at: usize },
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { at } => write!(f, "unexpected end of data at {at}"),
            Self::InvalidUtf8 { at } => write!(f, "invalid UTF-8 at {at}"),
        }
    }
}

impl std::error::Error for ReadError {}

/// Reads a format's bytes from the front of a slice.
#[derive(Debug)]
pub struct Reader<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// The offset of the next byte to read.
    #[must_use]
    pub fn pos(&self) -> usize {
        self.pos
    }

    #[must_use]
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|end| *end <= self.data.len())
            .ok_or(ReadError::Truncated { at: self.pos })?;
        let v = &self.data[self.pos..end];
        self.pos = end;
        Ok(v)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        let (array, _) = self
            .data
            .get(self.pos..)
            .and_then(<[u8]>::split_first_chunk::<N>)
            .ok_or(ReadError::Truncated { at: self.pos })?;
        self.pos += N;
        Ok(*array)
    }

    pub fn u8(&mut self) -> Result<u8, ReadError> {
        let [byte] = self.array()?;
        Ok(byte)
    }

    pub fn i8(&mut self) -> Result<i8, ReadError> {
        Ok(i8::from_le_bytes(self.array()?))
    }

    pub fn u16(&mut self) -> Result<u16, ReadError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32, ReadError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn i64(&mut self) -> Result<i64, ReadError> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    /// Any bit pattern, NaN and the infinities included.
    pub fn f32(&mut self) -> Result<f32, ReadError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    /// Any bit pattern, NaN and the infinities included.
    pub fn f64(&mut self) -> Result<f64, ReadError> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    fn string(&mut self, len: u16) -> Result<String, ReadError> {
        let at = self.pos;
        let bytes = self.bytes(usize::from(len))?;
        String::from_utf8(bytes.to_vec()).map_err(|_| ReadError::InvalidUtf8 { at })
    }

    /// A u16 length prefix, then that many bytes of UTF-8.
    /// Text cut short leaves the reader past the length,
    /// and text that is not UTF-8 leaves it past the text.
    pub fn prefixed_string(&mut self) -> Result<String, ReadError> {
        let len = self.u16()?;
        self.string(len)
    }

    /// A u8 length prefix, then that many bytes of UTF-8.
    /// Text cut short leaves the reader past the length,
    /// and text that is not UTF-8 leaves it past the text.
    pub fn prefixed_string_u8(&mut self) -> Result<String, ReadError> {
        let len = self.u8()?;
        self.string(u16::from(len))
    }
}

// For this crate's fixed-size structs:
// readers advance `*pos` and return `None` on truncated or out-of-range input,
// writers append at `*pos` into a buffer the caller has already sized to the struct's `SIZE`.

pub(crate) fn read_u16(data: &[u8], pos: &mut usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(*pos..*pos + 2)?.try_into().ok()?;
    *pos += 2;
    Some(u16::from_le_bytes(bytes))
}

pub(crate) fn read_u32(data: &[u8], pos: &mut usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(*pos..*pos + 4)?.try_into().ok()?;
    *pos += 4;
    Some(u32::from_le_bytes(bytes))
}

pub(crate) fn read_f32(data: &[u8], pos: &mut usize) -> Option<f32> {
    let bytes: [u8; 4] = data.get(*pos..*pos + 4)?.try_into().ok()?;
    *pos += 4;
    Some(f32::from_le_bytes(bytes))
}

pub(crate) fn read_finite_f32(data: &[u8], pos: &mut usize) -> Option<f32> {
    read_f32(data, pos).filter(|v| v.is_finite())
}

pub(crate) fn read_extent_f32(data: &[u8], pos: &mut usize) -> Option<f32> {
    read_finite_f32(data, pos).filter(|v| *v >= 0.0)
}

pub(crate) fn read_color(data: &[u8], pos: &mut usize) -> Option<Color> {
    Some(Color::from_raw(read_u32(data, pos)?))
}

pub(crate) fn write_u16(buf: &mut [u8], pos: &mut usize, v: u16) {
    buf[*pos..*pos + 2].copy_from_slice(&v.to_le_bytes());
    *pos += 2;
}

pub(crate) fn write_u32(buf: &mut [u8], pos: &mut usize, v: u32) {
    buf[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
    *pos += 4;
}

pub(crate) fn write_f32(buf: &mut [u8], pos: &mut usize, v: f32) {
    buf[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
    *pos += 4;
}

pub(crate) fn write_color(buf: &mut [u8], pos: &mut usize, c: Color) {
    write_u32(buf, pos, c.to_u32());
}

#[cfg(test)]
mod tests;
