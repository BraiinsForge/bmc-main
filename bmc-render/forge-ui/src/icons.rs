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

//! The Forge icon set, from Material Design Icons (licence in `assets/mdi/LICENSE-MDI`).
//!
//! The caller registers the icons it draws, with the renderer or the widget SDK,
//! and hands components the ids it gets back.
//! A widget's package carries only the icons it uses:
//! the packager drops every asset record nothing references.

use bmc_render_macros::include_svg;
use bmc_ui::SvgId;

use crate::state::Toggle;

/// A toggle's icon: filled when on, outline when off, as Android's Quick Settings draw them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconPair {
    pub on: Option<SvgId>,
    pub off: Option<SvgId>,
}

impl IconPair {
    /// Creates an `IconPair` showing `icon` in both states, for a control that never shows a state.
    #[must_use]
    pub fn from_icon(icon: Option<SvgId>) -> Self {
        Self {
            on: icon,
            off: icon,
        }
    }

    #[must_use]
    pub fn for_state(self, state: Toggle) -> Option<SvgId> {
        match state {
            Toggle::On => self.on,
            Toggle::Off => self.off,
        }
    }
}

/// An icon as both the renderer and the widget SDK register it.
#[cfg(target_arch = "wasm32")]
pub type Icon = bmc_ui::Svg<bmc_ui::PackageSource>;
/// An icon as both the renderer and the widget SDK register it.
#[cfg(not(target_arch = "wasm32"))]
pub type Icon = bmc_ui::Svg<bmc_ui::EmbeddedSource>;

pub const ALARM: Icon = include_svg!(bmc_ui, "assets/mdi/alarm.svg");
/// To the bottom of a list.
pub const ARROW_COLLAPSE_DOWN: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-collapse-down.svg");
/// To the top of a list.
pub const ARROW_COLLAPSE_UP: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-collapse-up.svg");
pub const ARROW_DOWN: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-down.svg");
/// Back.
pub const ARROW_LEFT: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-left.svg");
pub const ARROW_RIGHT: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-right.svg");
pub const ARROW_UP: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-up.svg");
pub const BRIGHTNESS: Icon = include_svg!(bmc_ui, "assets/mdi/brightness-6.svg");
pub const CHEVRON_DOWN: Icon = include_svg!(bmc_ui, "assets/mdi/chevron-down.svg");
pub const CHEVRON_RIGHT: Icon = include_svg!(bmc_ui, "assets/mdi/chevron-right.svg");
pub const CHEVRON_UP: Icon = include_svg!(bmc_ui, "assets/mdi/chevron-up.svg");
pub const CLOSE: Icon = include_svg!(bmc_ui, "assets/mdi/close.svg");
/// Settings.
pub const COG: Icon = include_svg!(bmc_ui, "assets/mdi/cog.svg");
pub const DELETE: Icon = include_svg!(bmc_ui, "assets/mdi/delete-outline.svg");
/// A cable to the network.
pub const ETHERNET: Icon = include_svg!(bmc_ui, "assets/mdi/ethernet.svg");
pub const LIGHTBULB: Icon = include_svg!(bmc_ui, "assets/mdi/lightbulb.svg");
pub const LIGHTBULB_OUTLINE: Icon = include_svg!(bmc_ui, "assets/mdi/lightbulb-outline.svg");
pub const PLUS: Icon = include_svg!(bmc_ui, "assets/mdi/plus.svg");
pub const RESTART: Icon = include_svg!(bmc_ui, "assets/mdi/restart.svg");
/// A device's name on the network.
pub const TAG_OUTLINE: Icon = include_svg!(bmc_ui, "assets/mdi/tag-outline.svg");
pub const VOLUME: Icon = include_svg!(bmc_ui, "assets/mdi/volume-high.svg");
/// Night mode.
pub const WEATHER_NIGHT: Icon = include_svg!(bmc_ui, "assets/mdi/weather-night.svg");
/// An address on the network.
pub const WEB: Icon = include_svg!(bmc_ui, "assets/mdi/web.svg");
pub const WIFI: Icon = include_svg!(bmc_ui, "assets/mdi/wifi.svg");
