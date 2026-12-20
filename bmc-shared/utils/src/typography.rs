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

//! The typographic characters the host's formatting emits, by name rather than by escape.
//! `bmc_wasm_sdk::typography` names `NBSP`, `ENDASH` and `DEGREE` again for widgets,
//! which cannot reach this crate on wasm32.

pub const NBSP: &str = "\u{a0}";
/// Between a time and its day period in English: `9:41 PM`.
pub const NARROW_NBSP: &str = "\u{202f}";
/// Either side of the dash of an English date range: `24 – 26 Dec`.
pub const THIN_SPACE: &str = "\u{2009}";
pub const ENDASH: &str = "\u{2013}";
pub const DEGREE: &str = "\u{b0}";
/// The left-to-right mark, which steers the direction of the neutral text beside it.
pub const LRM: char = '\u{200e}';
/// The right-to-left mark: an Arabic numeric date carries one before each slash.
pub const RLM: char = '\u{200f}';
/// The Arabic letter mark, a right-to-left mark of Arabic's own.
pub const ALM: char = '\u{061c}';
/// The minus sign, as Swedish writes one,
/// where English writes a hyphen-minus.
pub const MINUS: char = '\u{2212}';
/// The direction marks above, which steer the layout
/// of the text around them and read as no character.
pub const DIRECTION_MARKS: [char; 3] = [LRM, RLM, ALM];

/// Whether `text` is nothing but direction marks,
/// as opens a Hebrew currency pattern, true for empty text.
#[must_use]
pub fn only_direction_marks(text: &str) -> bool {
    text.chars().all(|ch| DIRECTION_MARKS.contains(&ch))
}

/// Whether `ch` is whitespace or a direction mark,
/// which `str::trim` leaves in place.
#[must_use]
pub fn is_space_or_direction_mark(ch: char) -> bool {
    ch.is_whitespace() || DIRECTION_MARKS.contains(&ch)
}
