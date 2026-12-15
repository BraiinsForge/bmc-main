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

//! Seven day toggles, each its own: one tap, one day.
//!
//! What the days mean stays with the caller, such as no day lit reading "Once",
//! and so do their order and names:
//! the caller knows the first day of the week and has the locale's short names.

use bmc_ui::{Node, props, row, touchable};

use crate::motion::RippleSample;
use crate::paint::centred_text;
use crate::shape::{Radii, pill};
use crate::state::{ChoiceLook, Toggle};
use crate::tile_body::TileBody;
use crate::{Theme, TypeRole};

pub const DIAMETER: f32 = 56.0;
const GAP: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayChips<'a> {
    /// In display order.
    pub days: [DayChip<'a>; 7],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayChip<'a> {
    /// The day's short name, two letters such as "Mo".
    pub label: &'a str,
    /// Flips at the tap, as a switch does.
    pub state: Toggle,
    pub key: &'a str,
    pub ripple: Option<RippleSample>,
}

impl DayChips<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        row(
            props!(gap: GAP),
            self.days.iter().map(|day| day.view(theme)),
        )
    }
}

impl DayChip<'_> {
    fn view(&self, theme: &Theme) -> Node {
        let radius = pill(DIAMETER);
        let ChoiceLook { fill, ink, weight } = self.state.choice_look(theme);
        let mut draws = TileBody {
            width: DIAMETER,
            height: DIAMETER,
            radii: Radii::new(radius),
            fill: Some(fill),
            ripple: self.ripple,
            ring: None,
        }
        .draws(theme);
        draws.push(centred_text(
            self.label,
            (radius, radius),
            TypeRole {
                weight,
                ..TypeRole::CAPTION
            }
            .style(ink),
        ));
        touchable(self.key, props!(width: DIAMETER, height: DIAMETER), draws)
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Color, Draw, Fill, Node, interaction_keys};

    use super::{DIAMETER, DayChip, DayChips};
    use crate::Theme;
    use crate::motion::RippleSample;
    use crate::state::Toggle;
    use crate::test_support::{canvases, ripples};

    const LABELS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

    fn weekdays(ripple: Option<RippleSample>) -> DayChips<'static> {
        DayChips {
            days: std::array::from_fn(|i| DayChip {
                label: LABELS[i],
                state: Toggle::from(i < 5),
                key: LABELS[i],
                ripple: if i == 0 { ripple } else { None },
            }),
        }
    }

    fn face(draws: &[Draw]) -> Option<Color> {
        if let Some(Draw::Circle {
            fill: Fill::Solid(color),
            ..
        }) = draws.first()
        {
            Some(*color)
        } else {
            None
        }
    }

    #[test]
    fn each_day_answers_to_its_own_key() {
        let node = weekdays(None).view(&Theme::default());
        assert_eq!(interaction_keys(&node), LABELS);
    }

    #[test]
    fn a_lit_day_lies_in_the_accent_and_an_unlit_one_in_grey() {
        let theme = Theme::default();
        let node = weekdays(None).view(&theme);
        let faces: Vec<_> = canvases(&node)
            .iter()
            .map(|(_, draws)| face(draws).expect("BUG: a chip is a disc"))
            .collect();
        assert_eq!(
            (faces[4], faces[5]),
            (
                theme.accent.primary_container,
                theme.scheme.surface_container_highest
            )
        );
    }

    #[test]
    fn a_ripple_keeps_to_its_disc() {
        let ripple = RippleSample {
            x: 50.0,
            y: 50.0,
            radius: 80.0,
            opacity: 1.0,
        };
        let node = weekdays(Some(ripple)).view(&Theme::default());
        let (_, draws) = canvases(&node)
            .into_iter()
            .next()
            .expect("BUG: seven chips");
        let [(_, points)] = ripples(&draws)
            .try_into()
            .expect("BUG: one chip is pressed");
        let centre = DIAMETER / 2.0;
        let within = |&(x, y): &(f32, f32)| (x - centre).hypot(y - centre) <= centre + 0.01;
        assert!(points.iter().all(within));
    }

    #[test]
    fn a_ripple_presses_only_its_own_chip() {
        let ripple = RippleSample {
            x: 20.0,
            y: 20.0,
            radius: 10.0,
            opacity: 1.0,
        };
        let node = weekdays(Some(ripple)).view(&Theme::default());
        let pressed = canvases(&node)
            .iter()
            .filter(|(_, draws)| draws.iter().any(|draw| matches!(draw, Draw::Path { .. })))
            .count();
        assert_eq!(pressed, 1);
    }

    #[test]
    fn seven_chips_span_the_editor_column() {
        let node = weekdays(None).view(&Theme::default());
        let Node::Row(props, chips) = node else {
            panic!("the chips lie in a row");
        };
        #[expect(clippy::cast_precision_loss, reason = "seven chips")]
        let count = chips.len() as f32;
        assert!((count * DIAMETER + (count - 1.0) * props.gap - 464.0).abs() < f32::EPSILON);
    }
}
