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

//! Photo Frame: a slideshow of photos, one up at a time,
//! each fitted whole into the widget or filling it.

pub mod cycle;
pub mod fit;
pub mod indicator;
pub mod landing;
#[cfg(target_arch = "wasm32")]
mod live;
pub mod loader;
mod manifest_params;
pub mod no_photos;
#[cfg(any(feature = "scene", test))]
pub mod samples;
pub mod slideshow;
#[cfg(test)]
mod testing;
pub mod view;

pub use manifest_params::{Params, Sizing};
