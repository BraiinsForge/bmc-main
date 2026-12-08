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

//! Text as a Wayland string argument can carry it.

/// `text` with each NUL replaced by [`char::REPLACEMENT_CHARACTER`],
/// which the wire can carry.
///
/// The generated senders refuse a NUL with `CString::new(..).unwrap()`
/// (wayland-scanner 0.31.11 `common.rs:543`), and that panic aborts
/// the compositor and bmc with it, as they share a process.
/// A NUL is replaced rather than dropped, so a name cannot turn into another one.
pub(crate) fn wire_text(text: impl Into<String>) -> String {
    let text = text.into();
    if text.contains('\0') {
        text.replace('\0', char::REPLACEMENT_CHARACTER.encode_utf8(&mut [0; 4]))
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::wire_text;

    #[test]
    fn a_nul_becomes_the_replacement_character() {
        let replaced = format!("Home{}Net", char::REPLACEMENT_CHARACTER);
        assert_eq!(wire_text("Home\0Net"), replaced);
    }

    #[test]
    fn text_without_a_nul_goes_out_as_it_is() {
        assert_eq!(wire_text("Café Wi-Fi"), "Café Wi-Fi");
    }
}
