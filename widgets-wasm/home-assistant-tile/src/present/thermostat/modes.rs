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

//! A thermostat's mode row: an icon chip for each mode where all of them fit, else ← mode →.

use bmc_wasm_sdk::typography::EMDASH;

use home_assistant::ServiceCall;

use super::{MODE, TARGET};
use crate::interaction::pending::{Request, Timing};
use crate::view::blocks::chips::{Chip, Chips, Role};
use crate::view::blocks::stepper::{Ends, Stepper, Touched, Track};
use crate::view::style::{Accent, Icon};
use crate::view::touches::Touches;

/// How the row draws a mode.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Look {
    pub(super) label: String,
    pub(super) icon: Icon,
    /// None for a mode drawn inactive, such as off.
    pub(super) accent: Option<Accent>,
}

/// A kind of mode the row can offer.
pub(super) trait RowMode: Clone + PartialEq {
    /// Home Assistant's name for it, which a pending choice holds.
    fn name(&self) -> &str;

    /// Choosing it turns the device off: a target still waiting is dropped once it goes,
    /// as it would turn the device on again.
    fn turns_off(&self) -> bool;
}

/// A mode the row offers.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Offered<M> {
    pub(super) mode: M,
    pub(super) look: Look,
}

/// The modes in the order the row shows them, and the one shown.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Modes<M> {
    offered: Vec<Offered<M>>,
    selected: Option<usize>,
    /// Drawn faint: a mode the picker stepped to until Home Assistant confirms it.
    faint: bool,
}

impl<M: RowMode> Modes<M> {
    /// `offered`, with `shown` selected where it is among them; none where nothing is offered.
    pub(super) fn new(offered: Vec<Offered<M>>, shown: Option<&M>, faint: bool) -> Option<Self> {
        (!offered.is_empty()).then(|| Self {
            selected: offered
                .iter()
                .position(|offered| Some(&offered.mode) == shown),
            offered,
            faint,
        })
    }

    /// A chip for each mode, or none where they do not all fit `width`.
    pub(super) fn chips(&self, can_act: bool, width: f32) -> Option<Chips> {
        let chips = Chips {
            key: MODE.name().to_owned(),
            chips: self
                .offered
                .iter()
                .map(|Offered { look, .. }| Chip {
                    label: look.label.clone(),
                    icon: Some(look.icon),
                    accent: look.accent.map(Accent::color),
                    enabled: can_act,
                })
                .collect(),
            selected: self.selected,
            role: Role::Options,
            width,
        };
        chips.all_fit().then_some(chips)
    }

    /// ← mode → where the chips do not all fit `width`.
    pub(super) fn picker(&self, can_act: bool, width: f32) -> Option<Stepper> {
        if self.chips(can_act, width).is_some() {
            return None;
        }
        let last = self.offered.len().saturating_sub(1);
        Some(Stepper {
            key: MODE.name().to_owned(),
            ends: Ends::Arrows,
            down: can_act && self.selected.is_some_and(|at| at > 0),
            up: can_act && self.selected.is_none_or(|at| at < last),
            pending: self.faint,
            track: Track::Value(
                self.selected
                    .and_then(|at| self.offered.get(at))
                    .map_or(EMDASH, |offered| offered.look.label.as_str())
                    .to_owned(),
            ),
            width,
        })
    }

    /// The mode a finger lifted from the row asks for through `call`: at once from a chip,
    /// once the taps stop from ← →, so a mode passed on the way never reaches the device.
    pub(super) fn asked(
        &self,
        touches: &Touches,
        can_act: bool,
        width: f32,
        call: impl FnOnce(&M) -> ServiceCall,
    ) -> Option<Request> {
        let (at, timing) = match self
            .chips(can_act, width)
            .and_then(|chips| chips.touched(touches))
        {
            Some(chip) => (chip, Timing::Now),
            None => (self.stepped_to(touches, can_act, width)?, Timing::AfterTaps),
        };
        let mode = &self.offered.get(at)?.mode;
        let request = Request::choice(MODE, mode.name().to_owned(), call(mode), timing);
        Some(if mode.turns_off() {
            request.superseding_once_sent(&[TARGET])
        } else {
            request
        })
    }

    /// The mode ← or → moves to, where the row is a picker.
    fn stepped_to(&self, touches: &Touches, can_act: bool, width: f32) -> Option<usize> {
        match (
            self.picker(can_act, width)?.touched(touches)?,
            self.selected,
        ) {
            (Touched::Up, None) => Some(0),
            (Touched::Up, Some(at)) => Some(at + 1),
            (Touched::Down, Some(at)) => at.checked_sub(1),
            (Touched::Down, None) | (Touched::Set(_), _) => None,
        }
    }
}
