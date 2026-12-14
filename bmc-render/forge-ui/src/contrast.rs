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

//! WCAG 2's contrast ratio, the measure every accent preset is held to.

use bmc_ui::Color;
use palette::color_difference::Wcag21RelativeContrast;

use crate::theme::srgb;

/// WCAG 2's contrast ratio between two opaque colours, from 1 to 21.
pub fn wcag_ratio(a: Color, b: Color) -> f32 {
    srgb(a).relative_contrast(srgb(b))
}

#[cfg(test)]
mod tests {
    use bmc_ui::Color;

    use super::wcag_ratio;

    const WHITE: Color = Color::from_hex(0xFFFFFF);

    fn assert_near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.01,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn red_weighs_as_wcag_weighs_it_so_the_channels_reach_palette_in_order() {
        assert_near(wcag_ratio(Color::from_hex(0xFF0000), WHITE), 4.00);
    }
}
