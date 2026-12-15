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

//! A round button holding one icon, such as Back or Close.

use bmc_ui::{Draw, Node, SvgId, props, touchable};

use crate::Theme;
use crate::motion::RippleSample;
use crate::paint::glyph;
use crate::shape::{Radii, pill};
use crate::state::Availability;
use crate::tile_body::TileBody;

pub const SIZE: f32 = 48.0;
const ICON_SIZE: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconButton<'a> {
    pub icon: Option<SvgId>,
    pub availability: Availability,
    /// The press under the finger. A disabled button shows none.
    pub ripple: Option<RippleSample>,
    pub key: &'a str,
}

impl IconButton<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        self.view_at(theme, SIZE)
    }

    /// The button `size` across, for a control whose buttons are larger than the standard one.
    pub(crate) fn view_at(&self, theme: &Theme, size: f32) -> Node {
        touchable(
            self.key,
            props!(width: size, height: size),
            self.draws(theme, size),
        )
    }

    fn draws(&self, theme: &Theme, size: f32) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let (fill, glyph_color, ripple) = match self.availability {
            Availability::Enabled => (
                scheme.surface_container_highest,
                scheme.on_surface,
                self.ripple,
            ),
            Availability::Disabled => (scheme.surface_container, scheme.outline_variant, None),
        };
        let mut draws = TileBody {
            width: size,
            height: size,
            radii: Radii::new(pill(size)),
            fill: Some(fill),
            ripple,
            ring: None,
        }
        .draws(theme);
        draws.push(glyph(
            self.icon,
            (size / 2.0, size / 2.0),
            ICON_SIZE,
            glyph_color,
        ));
        draws
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, interaction_keys};

    use super::{IconButton, SIZE};
    use crate::Theme;
    use crate::motion::RippleSample;
    use crate::state::Availability;
    use crate::test_support::ripples;

    const RIPPLE: RippleSample = RippleSample {
        x: 10.0,
        y: 10.0,
        radius: 20.0,
        opacity: 1.0,
    };

    fn pressed(availability: Availability) -> IconButton<'static> {
        IconButton {
            icon: None,
            availability,
            ripple: Some(RIPPLE),
            key: "close",
        }
    }

    fn draws_ripple(button: &IconButton<'_>) -> bool {
        !ripples(&button.draws(&Theme::default(), SIZE)).is_empty()
    }

    #[test]
    fn a_pressed_button_ripples() {
        assert!(draws_ripple(&pressed(Availability::Enabled)));
    }

    #[test]
    fn a_disabled_button_never_ripples() {
        assert!(!draws_ripple(&pressed(Availability::Disabled)));
    }

    #[test]
    fn a_disabled_button_dims_its_icon() {
        let theme = Theme::default();
        let icon_color = |availability| {
            pressed(availability)
                .draws(&theme, SIZE)
                .into_iter()
                .find_map(|draw| {
                    if let Draw::Svg { color, .. } = draw {
                        Some(color)
                    } else {
                        None
                    }
                })
                .expect("BUG: a button draws its icon")
        };
        assert_ne!(
            icon_color(Availability::Disabled),
            icon_color(Availability::Enabled)
        );
    }

    #[test]
    fn a_button_answers_to_its_key() {
        let node = pressed(Availability::Enabled).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["close"]);
    }
}
