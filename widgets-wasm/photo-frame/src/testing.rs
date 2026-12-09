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

//! Test helpers shared by the view's and the overlay's tests.

use bmc_wasm_sdk::Draw;

/// Where a draw sits in its canvas.
pub fn anchors(draw: &Draw) -> Vec<(f32, f32)> {
    match draw {
        Draw::Rect { x, y, w, h, .. } | Draw::Bitmap { x, y, w, h, .. } => {
            vec![(*x, *y), (x + w, y + h)]
        }
        Draw::Circle { cx, cy, r, .. } => vec![(cx - r, cy - r), (cx + r, cy + r)],
        Draw::Path { points, .. } => points.clone(),
        Draw::Text { x, y, .. } => vec![(*x, *y)],
        other => panic!("the photo frame draws no {other:?}"),
    }
}
