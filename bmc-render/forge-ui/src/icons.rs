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

/// An icon as both the renderer and the widget SDK register it.
#[cfg(target_arch = "wasm32")]
pub type Icon = bmc_ui::Svg<bmc_ui::PackageSource>;
/// An icon as both the renderer and the widget SDK register it.
#[cfg(not(target_arch = "wasm32"))]
pub type Icon = bmc_ui::Svg<bmc_ui::EmbeddedSource>;

/// Back.
pub const ARROW_LEFT: Icon = include_svg!(bmc_ui, "assets/mdi/arrow-left.svg");
pub const CHEVRON_DOWN: Icon = include_svg!(bmc_ui, "assets/mdi/chevron-down.svg");
pub const CHEVRON_RIGHT: Icon = include_svg!(bmc_ui, "assets/mdi/chevron-right.svg");
pub const CHEVRON_UP: Icon = include_svg!(bmc_ui, "assets/mdi/chevron-up.svg");
pub const CLOSE: Icon = include_svg!(bmc_ui, "assets/mdi/close.svg");
/// Settings.
pub const COG: Icon = include_svg!(bmc_ui, "assets/mdi/cog.svg");
pub const PLUS: Icon = include_svg!(bmc_ui, "assets/mdi/plus.svg");
