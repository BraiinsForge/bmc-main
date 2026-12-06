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

//! Reading back what a view built, for the components' tests.

use bmc_ui::{Color, Draw, Fill, PathPaint};

use crate::Theme;

/// The press ripples among `draws`: polygons in the state layer's colour, at any opacity.
pub(crate) fn ripples(draws: &[Draw]) -> Vec<(Color, Vec<(f32, f32)>)> {
    let layer = Theme::default().scheme.state_layer();
    let rgb = |color: Color| (color.red(), color.green(), color.blue());
    draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Path {
                points,
                paint: PathPaint::Fill(Fill::Solid(color)),
                ..
            } = draw
                && rgb(*color) == rgb(layer)
            {
                Some((*color, points.clone()))
            } else {
                None
            }
        })
        .collect()
}
