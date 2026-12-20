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

//! A type's bytes between a widget and its host,
//! laid out once for both directions.

use std::borrow::Cow;

use bmc_ui::wire::{Reader, Writer};

/// A type's bytes, written and read by the one impl.
pub(crate) trait Wire: Sized {
    fn put(&self, out: &mut Writer<'_>);

    fn take(bytes: &mut Reader<'_>) -> Option<Self>;
}

/// `None` where a count or a length is past what its prefix carries.
pub(crate) fn encode<T: Wire>(value: &T) -> Option<Vec<u8>> {
    encode_with(|out| value.put(out))
}

/// [`encode`] for what `put` writes,
/// such as a slice no `Wire` impl takes.
pub(crate) fn encode_with(put: impl FnOnce(&mut Writer<'_>)) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut out = Writer::new(&mut bytes);
    put(&mut out);
    out.overflow().is_none().then_some(bytes)
}

/// `None` for bytes that are not the type's, cut short or left over.
pub(crate) fn decode<T: Wire>(bytes: &[u8]) -> Option<T> {
    let mut bytes = Reader::new(bytes);
    let value = T::take(&mut bytes)?;
    (bytes.remaining() == 0).then_some(value)
}

/// A text: a length byte, then its UTF-8.
pub(crate) struct Text<'a>(Cow<'a, str>);

impl<'a> From<&'a String> for Text<'a> {
    fn from(text: &'a String) -> Self {
        Self(Cow::Borrowed(text))
    }
}

impl<'a> From<&'a str> for Text<'a> {
    fn from(text: &'a str) -> Self {
        Self(Cow::Borrowed(text))
    }
}

impl From<Text<'_>> for String {
    fn from(text: Text<'_>) -> Self {
        text.0.into_owned()
    }
}

impl Wire for Text<'_> {
    fn put(&self, out: &mut Writer<'_>) {
        out.str_u8(&self.0, "a text is longer than its length byte counts");
    }

    fn take(bytes: &mut Reader<'_>) -> Option<Self> {
        bytes.prefixed_string_u8().ok().map(Cow::Owned).map(Self)
    }
}
