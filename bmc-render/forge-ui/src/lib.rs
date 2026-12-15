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

//! Forge Material: the components of the Forge design language,
//! drawn from `bmc-ui` primitives only.
//!
//! A widget compiles its own copy and sends the host nothing but the encoded tree,
//! so a new component or a changed look ships with the widget, never with a host update.
//! Overlays run the same code natively.
//!
//! The crate root holds the components and the types several of them share;
//! a component's own parts live in its module.

pub mod category_item;
#[cfg(test)]
mod contrast;
pub mod day_chips;
pub mod dialog;
pub mod header_bar;
pub mod hold_row;
pub mod icon_button;
pub mod icons;
mod layout;
pub mod list;
pub mod motion;
pub mod nav_tile;
pub mod pager;
mod paint;
pub mod pill_button;
pub mod qr_card;
pub mod shape;
pub mod slider;
pub mod spacing;
pub mod state;
pub mod switch;
#[cfg(test)]
mod test_support;
pub mod theme;
pub mod tile_body;
pub mod time_wheel;
pub mod toggle_tile;
pub mod typography;

pub use category_item::CategoryItem;
pub use day_chips::DayChips;
pub use dialog::Dialog;
pub use header_bar::HeaderBar;
pub use hold_row::HoldRow;
pub use icon_button::IconButton;
pub use list::{ListGroup, ListRow};
pub use motion::{Ripple, RippleSample};
pub use nav_tile::NavTile;
pub use pager::Pager;
pub use pill_button::PillButton;
pub use qr_card::{HostQrCard, QrCard};
pub use slider::Slider;
pub use state::{Availability, Toggle};
pub use switch::Switch;
pub use theme::{Accent, AccentPreset, Appearance, Scheme, Theme};
pub use time_wheel::TimeWheel;
pub use toggle_tile::ToggleTile;
pub use typography::TypeRole;
