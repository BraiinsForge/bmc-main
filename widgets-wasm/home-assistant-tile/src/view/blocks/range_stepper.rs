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

//! The two ends of a range between two buttons that step the selected one; a tap on the other end selects it.

use bmc_wasm_sdk::*;

use super::control_button::{ControlButton, Face, Look};
use crate::view::style::{CONTROL_HEIGHT, Icon, row_spacing};
use crate::view::touches::{Touches, part_key};

const DOWN: &str = "down";
const UP: &str = "up";
const LOW: &str = "low";
const HIGH: &str = "high";
const SIGN_SIZE: u32 = 32;
/// The end not selected, beside a wide selected one.
const COMPACT_WIDTH: f32 = 66.0;
const EVEN_ICON_SIZE: f32 = 30.0;
const EVEN_TEXT_SIZE: u32 = 30;
const EXPANDED_ICON_SIZE: f32 = 24.0;
const EXPANDED_TEXT_SIZE: u32 = 28;
/// Taller than a line of the wide end's value and shorter than two:
/// autofit shrinks a value to its box's height too, and wraps a long one where a second line fits.
const EXPANDED_LINE: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Low,
    High,
}

impl End {
    fn part(self) -> &'static str {
        match self {
            Self::Low => LOW,
            Self::High => HIGH,
        }
    }
}

/// How one end is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    pub icon: Icon,
    /// The fill while selected, which − and + wear too.
    pub color: Color,
    /// With the unit, as a wide end shows it.
    pub value: String,
    /// Without it, as a compact end shows it.
    pub number: String,
}

/// How the two ends share the row between − and +.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Two equal halves.
    Even,
    /// The selected end wide, the other compact: its icon over its number.
    Expanded,
}

#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent: an end stays selectable where neither sign has room"
)]
pub struct RangeStepper {
    pub key: String,
    pub low: Side,
    pub high: Side,
    pub selected: End,
    pub layout: Layout,
    /// Stepping the selected end down has somewhere to go; the button is dimmed and does nothing otherwise.
    pub down: bool,
    pub up: bool,
    /// An end can be selected; both are dimmed and do nothing otherwise.
    pub selects: bool,
    /// Home Assistant has yet to confirm the values: they are drawn faint.
    pub pending: bool,
    pub width: f32,
}

/// A touch on a [`RangeStepper`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touched {
    Down,
    Up,
    /// The end not selected, which a tap selects.
    Select(End),
}

impl RangeStepper {
    /// The low end always on the left, so selecting the other swaps only the widths.
    #[must_use]
    pub fn view(&self, touches: &Touches) -> Node {
        let (_, gap) = row_spacing(self.width);
        let [down, up] = self.signs();
        row(
            props!(gap: gap),
            [
                down.view(touches),
                self.end(End::Low).view(touches),
                self.end(End::High).view(touches),
                up.view(touches),
            ],
        )
    }

    #[must_use]
    pub fn touched(&self, touches: &Touches) -> Option<Touched> {
        let (part, _) = touches.released_part(&self.key)?;
        match part {
            DOWN if self.down => Some(Touched::Down),
            UP if self.up => Some(Touched::Up),
            LOW if self.selects_other(End::Low) => Some(Touched::Select(End::Low)),
            HIGH if self.selects_other(End::High) => Some(Touched::Select(End::High)),
            _ => None,
        }
    }

    /// The touches of a finger lifted where it makes `touched`.
    #[must_use]
    pub fn tap(&self, touched: Touched) -> Touches {
        self.button(touched).tap()
    }

    /// The touches of a finger on the part `touched` names.
    #[must_use]
    pub fn hold(&self, touched: Touched) -> Touches {
        self.button(touched).hold()
    }

    fn button(&self, touched: Touched) -> ControlButton {
        let [down, up] = self.signs();
        match touched {
            Touched::Down => down,
            Touched::Up => up,
            Touched::Select(end) => self.end(end),
        }
    }

    fn selects_other(&self, end: End) -> bool {
        self.selects && end != self.selected
    }

    fn side(&self, end: End) -> &Side {
        match end {
            End::Low => &self.low,
            End::High => &self.high,
        }
    }

    fn end(&self, end: End) -> ControlButton {
        let (button, gap) = row_spacing(self.width);
        let ends = (self.width - 2.0 * button - 3.0 * gap).max(0.0);
        let side = self.side(end);
        let selected = end == self.selected;
        let (width, face) = match (self.layout, selected) {
            (Layout::Even, _) => (
                ends / 2.0,
                Face::IconBeside {
                    icon: side.icon,
                    icon_size: EVEN_ICON_SIZE,
                    text: side.value.clone(),
                    size: EVEN_TEXT_SIZE,
                    faint: self.pending,
                },
            ),
            // Barely wider than a value, so a long one such as 100,25 °F is shrunk to fit.
            (Layout::Expanded, true) => (
                (ends - COMPACT_WIDTH).max(0.0),
                Face::IconBesideFitted {
                    icon: side.icon,
                    icon_size: EXPANDED_ICON_SIZE,
                    text: side.value.clone(),
                    size: EXPANDED_TEXT_SIZE,
                    line: EXPANDED_LINE,
                    faint: self.pending,
                },
            ),
            (Layout::Expanded, false) => (
                COMPACT_WIDTH,
                Face::IconOver {
                    icon: side.icon,
                    text: side.number.clone(),
                    faint: self.pending,
                },
            ),
        };
        ControlButton {
            key: part_key(&self.key, end.part()),
            face,
            look: if selected {
                Look::Accent(side.color)
            } else {
                Look::Plain
            },
            width,
            height: CONTROL_HEIGHT,
            enabled: self.selects,
        }
    }

    /// − and +, in the selected end's colour.
    fn signs(&self) -> [ControlButton; 2] {
        let (button, _) = row_spacing(self.width);
        let color = self.side(self.selected).color;
        [("\u{2212}", DOWN, self.down), ("+", UP, self.up)].map(|(sign, part, enabled)| {
            ControlButton {
                key: part_key(&self.key, part),
                face: Face::Text {
                    text: sign.to_owned(),
                    size: SIGN_SIZE,
                },
                look: Look::Accent(color),
                width: button,
                height: CONTROL_HEIGHT,
                enabled,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::icons::CHECK;
    use crate::view::touches::middle;
    use bmc_wasm_sdk::wasm_test;

    fn side(value: &str) -> Side {
        Side {
            icon: Icon(&CHECK),
            color: WHITE,
            value: fmt!("{value} °C"),
            number: value.to_owned(),
        }
    }

    fn range() -> RangeStepper {
        RangeStepper {
            key: "c1".to_owned(),
            low: side("21,0"),
            high: side("24,0"),
            selected: End::Low,
            layout: Layout::Even,
            down: true,
            up: true,
            selects: true,
            pending: false,
            width: 400.0,
        }
    }

    #[wasm_test]
    fn each_touch_reads_back_as_itself() {
        for layout in [Layout::Even, Layout::Expanded] {
            let range = RangeStepper { layout, ..range() };
            for touched in [Touched::Down, Touched::Up, Touched::Select(End::High)] {
                assert_eq!(
                    range.touched(&range.tap(touched)),
                    Some(touched),
                    "{layout:?}"
                );
            }
        }
    }

    #[wasm_test]
    fn a_tap_on_the_selected_end_does_nothing() {
        let range = range();
        assert_eq!(range.touched(&range.tap(Touched::Select(End::Low))), None);
        let high = RangeStepper {
            selected: End::High,
            ..range
        };
        assert_eq!(
            high.touched(&high.tap(Touched::Select(End::Low))),
            Some(Touched::Select(End::Low))
        );
    }

    #[wasm_test]
    fn a_sign_with_nowhere_to_go_takes_its_touch_and_does_nothing() {
        let range = RangeStepper {
            up: false,
            ..range()
        };
        assert_eq!(range.touched(&range.tap(Touched::Up)), None);
        assert_eq!(
            range.touched(&range.tap(Touched::Down)),
            Some(Touched::Down)
        );
    }

    #[wasm_test]
    fn ends_that_cannot_be_selected_do_nothing() {
        let range = RangeStepper {
            selects: false,
            ..range()
        };
        assert_eq!(range.touched(&range.tap(Touched::Select(End::High))), None);
    }

    #[wasm_test]
    fn the_ends_and_the_signs_fill_the_row_in_either_layout() {
        for layout in [Layout::Even, Layout::Expanded] {
            for selected in [End::Low, End::High] {
                let range = RangeStepper {
                    selected,
                    layout,
                    ..range()
                };
                let (button, gap) = row_spacing(range.width);
                let ends = range.end(End::Low).width + range.end(End::High).width;
                assert_eq!(
                    ends + 2.0 * button + 3.0 * gap,
                    range.width,
                    "{layout:?}, {selected:?}"
                );
            }
        }
    }

    #[wasm_test]
    fn the_selected_end_is_the_wide_one_when_expanded() {
        let range = RangeStepper {
            layout: Layout::Expanded,
            selected: End::High,
            ..range()
        };
        assert!(range.end(End::High).width > range.end(End::Low).width);
        assert_eq!(range.end(End::Low).width, COMPACT_WIDTH);
    }

    #[wasm_test]
    fn only_the_wide_end_shrinks_its_value_to_fit() {
        let expanded = RangeStepper {
            layout: Layout::Expanded,
            ..range()
        };
        assert!(
            matches!(expanded.end(End::Low).face, Face::IconBesideFitted { .. }),
            "the wide end, barely wider than its value"
        );
        assert!(
            matches!(range().end(End::Low).face, Face::IconBeside { .. }),
            "an even end, with room to spare"
        );
    }

    #[wasm_test]
    fn another_blocks_touches_are_none_of_this_ones() {
        let range = range();
        for other in ["c2:up", "c10:low", "c1", "card"] {
            assert_eq!(
                range.touched(&Touches::tap(other, middle(64.0, 64.0))),
                None,
                "{other}"
            );
        }
    }
}
