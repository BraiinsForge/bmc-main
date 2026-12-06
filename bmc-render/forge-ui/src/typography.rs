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

//! The type scale, set in Deck Sans, whose tabular digits and dotted zero come with the face.

use bmc_ui::{Color, FontFamily, FontWeight, Node, PropsData, TextStyle, col, props};

/// How far Deck Sans's capitals sit above the middle of a line, in em:
/// a line centres its glyph box, 0.78 em above the baseline and 0.22 em below it,
/// while the capitals reach 0.698 em.
const CAP_RISE: f32 = 0.069;

/// A size and weight from the scale; the colour comes from the theme where it is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeRole {
    pub size: u32,
    pub weight: FontWeight,
}

impl TypeRole {
    /// The largest figures, such as a time.
    pub const DISPLAY: Self = Self::new(36, FontWeight::BOLD);
    /// A page's or a dialog's title.
    pub const HEADLINE: Self = Self::new(28, FontWeight::BOLD);
    /// A control's title.
    pub const TITLE: Self = Self::new(24, FontWeight::BOLD);
    /// Running text.
    pub const BODY: Self = Self::new(24, FontWeight::REGULAR);
    /// A button's words.
    pub const LABEL: Self = Self::new(22, FontWeight::SEMIBOLD);
    /// Secondary text.
    pub const BODY_SMALL: Self = Self::new(22, FontWeight::REGULAR);
    /// Supporting text.
    pub const CAPTION: Self = Self::new(20, FontWeight::REGULAR);
    /// The smallest text the design sets.
    pub const CAPTION_SMALL: Self = Self::new(18, FontWeight::REGULAR);

    /// The whole scale, largest first, under the names the design uses.
    pub const ALL: [(&'static str, Self); 8] = [
        ("display", Self::DISPLAY),
        ("headline", Self::HEADLINE),
        ("title", Self::TITLE),
        ("body", Self::BODY),
        ("label", Self::LABEL),
        ("body_small", Self::BODY_SMALL),
        ("caption", Self::CAPTION),
        ("caption_small", Self::CAPTION_SMALL),
    ];

    const fn new(size: u32, weight: FontWeight) -> Self {
        Self { size, weight }
    }

    #[must_use]
    pub fn style(self, color: Color) -> TextStyle {
        TextStyle {
            size: self.size,
            color,
            weight: self.weight,
            family: FontFamily::DeckSans,
            ..TextStyle::default()
        }
    }

    /// `line`, one line set in this role, lowered by [`CAP_RISE`] so that a row centring it
    /// beside icons and buttons centres its capitals rather than its line box.
    /// `props` are the wrapper's, such as the `flex` the line would have taken.
    #[must_use]
    pub fn cap_centred(self, props: PropsData, line: Node) -> Node {
        #[expect(clippy::cast_precision_loss, reason = "a font size in px")]
        let rise = CAP_RISE * self.size as f32;
        col(props, [col(props!(height: 2.0 * rise), []), line])
    }
}

#[cfg(test)]
mod tests {
    use super::TypeRole;

    /// The smallest size that still reads at the Deck's viewing distance.
    const SMALLEST_LEGIBLE: u32 = 18;

    #[test]
    fn nothing_is_set_below_the_smallest_legible_size() {
        for (name, role) in TypeRole::ALL {
            assert!(
                role.size >= SMALLEST_LEGIBLE,
                "{name} is {} px, under {SMALLEST_LEGIBLE}",
                role.size
            );
        }
    }
}
