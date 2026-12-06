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

/// WCAG 2's contrast ratio between two opaque colours, from 1 to 21.
pub fn wcag_ratio(a: Color, b: Color) -> f32 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn relative_luminance(color: Color) -> f32 {
    let linear = |channel: u8| {
        let c = f32::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.red()) + 0.7152 * linear(color.green()) + 0.0722 * linear(color.blue())
}

#[cfg(test)]
mod tests {
    use bmc_ui::Color;

    use super::wcag_ratio;

    const BLACK: Color = Color::from_hex(0x000000);
    const WHITE: Color = Color::from_hex(0xFFFFFF);

    fn assert_near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.01,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn black_and_white_are_wcags_widest_ratio_either_way_round() {
        assert_near(wcag_ratio(BLACK, WHITE), 21.0);
        assert_near(wcag_ratio(WHITE, BLACK), 21.0);
    }

    #[test]
    fn wcag_matches_the_reference_for_a_mid_grey() {
        assert_near(wcag_ratio(Color::from_hex(0x777777), WHITE), 4.48);
    }
}
