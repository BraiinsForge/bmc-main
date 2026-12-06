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

//! The states several components share.

use bmc_ui::{Color, FontWeight};

use crate::{Scheme, Theme};

/// A two-state control's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Off,
    On,
}

impl From<bool> for Toggle {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// How a pill-shaped choice draws.
pub(crate) struct ChoiceLook {
    pub fill: Color,
    /// The label's colour, on `fill`.
    pub ink: Color,
    pub weight: FontWeight,
}

impl Toggle {
    /// The accent's fill and bold when on, grey and regular when off.
    pub(crate) fn choice_look(self, theme: &Theme) -> ChoiceLook {
        match self {
            Self::On => ChoiceLook {
                fill: theme.accent.primary_container,
                ink: theme.accent.on_primary_container,
                weight: FontWeight::BOLD,
            },
            Self::Off => ChoiceLook {
                fill: theme.scheme.surface_container_highest,
                ink: theme.scheme.on_surface_variant,
                weight: FontWeight::REGULAR,
            },
        }
    }
}

/// Whether a control answers a touch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    #[default]
    Enabled,
    Disabled,
}

impl Availability {
    /// How a control in this state shows `color`.
    #[must_use]
    pub fn paint(self, scheme: &Scheme, color: Color) -> Color {
        match self {
            Self::Enabled => color,
            Self::Disabled => scheme.disabled(color),
        }
    }
}
