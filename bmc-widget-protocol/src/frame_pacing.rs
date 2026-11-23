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

//! How often the compositor paces widgets, which it reads from `BMC_FRAME_PACING`.

use std::fmt;

pub const BMC_FRAME_PACING_ENV: &str = "BMC_FRAME_PACING";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FramePacing {
    /// About every second vblank: the default.
    #[default]
    Half,
    /// Every vblank.
    Panel,
}

impl FramePacing {
    /// An unset value is half; an unknown one is refused, for the caller to report.
    pub fn parse(value: Option<&str>) -> Result<Self, &str> {
        match value {
            None | Some("half") => Ok(Self::Half),
            Some("panel") => Ok(Self::Panel),
            Some(other) => Err(other),
        }
    }
}

impl fmt::Display for FramePacing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Half => "half",
            Self::Panel => "panel",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::FramePacing;

    #[test]
    fn pacing_stays_at_half_unless_set() {
        assert_eq!(FramePacing::parse(None), Ok(FramePacing::Half));
    }

    #[test]
    fn panel_pacing_is_chosen_by_name() {
        assert_eq!(FramePacing::parse(Some("panel")), Ok(FramePacing::Panel));
    }

    #[test]
    fn an_unknown_pacing_is_refused() {
        assert_eq!(FramePacing::parse(Some("Panel")), Err("Panel"));
    }
}
