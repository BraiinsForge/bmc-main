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

//! Material's switch, scaled to 64 × 36: a filled track with a large thumb when on,
//! an outlined track with a small one when off.

use bmc_ui::{Draw, Fill, Node, props, touchable};

use crate::Theme;
use crate::paint::rounded_rect;
use crate::shape::{Radii, pill};
use crate::state::{Availability, Toggle};

pub const WIDTH: f32 = 64.0;
pub const HEIGHT: f32 = 36.0;
const ON_THUMB: f32 = 28.0;
const OFF_THUMB: f32 = 20.0;
const OUTLINE: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch<'a> {
    pub state: Toggle,
    pub availability: Availability,
    pub key: &'a str,
}

impl Switch<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        touchable(
            self.key,
            props!(width: WIDTH, height: HEIGHT),
            self.draws(theme),
        )
    }

    fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let shown = |color| self.availability.paint(scheme, color);
        let thumb_inset = pill(HEIGHT);
        let (mut draws, thumb_x, thumb, thumb_color) = match self.state {
            Toggle::On => (
                rounded_rect(
                    0.0,
                    0.0,
                    WIDTH,
                    HEIGHT,
                    Radii::new(pill(HEIGHT)),
                    shown(theme.accent.primary_container),
                ),
                WIDTH - thumb_inset,
                ON_THUMB,
                shown(theme.accent.on_primary_container),
            ),
            Toggle::Off => {
                let mut track = rounded_rect(
                    0.0,
                    0.0,
                    WIDTH,
                    HEIGHT,
                    Radii::new(pill(HEIGHT)),
                    shown(scheme.outline),
                );
                let inner_height = HEIGHT - 2.0 * OUTLINE;
                track.extend(rounded_rect(
                    OUTLINE,
                    OUTLINE,
                    WIDTH - 2.0 * OUTLINE,
                    inner_height,
                    Radii::new(pill(inner_height)),
                    shown(scheme.surface_container),
                ));
                (track, thumb_inset, OFF_THUMB, shown(scheme.outline))
            }
        };
        draws.push(Draw::Circle {
            cx: thumb_x,
            cy: HEIGHT / 2.0,
            r: thumb / 2.0,
            fill: Fill::Solid(thumb_color),
        });
        draws
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Draw, Fill, interaction_keys};

    use super::{OFF_THUMB, ON_THUMB, Switch, WIDTH};
    use crate::Theme;
    use crate::state::{Availability, Toggle};

    fn switch(state: Toggle, availability: Availability) -> Switch<'static> {
        Switch {
            state,
            availability,
            key: "night-mode",
        }
    }

    fn thumb_x(switch: &Switch<'_>, diameter: f32) -> f32 {
        switch
            .draws(&Theme::default())
            .into_iter()
            .find_map(|draw| {
                if let Draw::Circle { cx, r, .. } = draw
                    && (r - diameter / 2.0).abs() < f32::EPSILON
                {
                    Some(cx)
                } else {
                    None
                }
            })
            .expect("BUG: a switch draws its thumb")
    }

    #[test]
    fn an_on_switch_has_its_thumb_at_the_right() {
        let on = switch(Toggle::On, Availability::Enabled);
        assert!(thumb_x(&on, ON_THUMB) > WIDTH / 2.0);
    }

    #[test]
    fn an_off_switch_has_its_thumb_at_the_left() {
        let off = switch(Toggle::Off, Availability::Enabled);
        assert!(thumb_x(&off, OFF_THUMB) < WIDTH / 2.0);
    }

    #[test]
    fn a_disabled_switch_never_shows_the_accent() {
        let theme = Theme::default();
        let accent = Fill::Solid(theme.accent.primary_container);
        let draws = switch(Toggle::On, Availability::Disabled).draws(&theme);
        assert!(!draws.iter().any(|draw| matches!(
            draw,
            Draw::Rect { fill, .. } | Draw::Circle { fill, .. } if *fill == accent
        )));
    }

    #[test]
    fn a_switch_answers_to_its_key() {
        let node = switch(Toggle::Off, Availability::Enabled).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["night-mode"]);
    }
}
