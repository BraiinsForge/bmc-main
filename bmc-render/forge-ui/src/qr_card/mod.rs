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

//! A QR code drawn inverted, light modules straight on the surface, with rounded eyes
//! and accent brackets around it, their radii concentric with the eyes'.
//!
//! [`QrCard`] encodes the code itself rather than through the host's `Draw::Qr`,
//! which neither rounds the eyes nor tells how many modules it drew,
//! and the brackets are placed by the modules.
//! With nothing to encode, it keeps its place as a skeleton: its brackets and its eyes, greyed.
//!
//! [`HostQrCard`] leaves the code to the host's `Draw::Qr`, so a widget spends no fuel encoding it.
//! Its eyes are square, and the code spans the card,
//! so the brackets cross its quiet zone as [`QrCard`]'s do.

use bmc_ui::{Color, Draw, Fill, Interpolation, Node, PathPaint, QrStyle, canvas, props};
use qrcodegen::{QrCode, QrCodeEcc};

use crate::Theme;
use crate::paint::{corners, rounded_rect};
use crate::shape::{RADIUS_LARGE, Radii};

/// Medium, as the host's QR uses: enough slack to scan a code photographed off a screen.
const ECC: QrCodeEcc = QrCodeEcc::Medium;
/// The margin around the code, in modules: the standard's quiet zone,
/// which the thin accent brackets cross without stopping a scan.
const QUIET_ZONE_MODULES: u8 = 4;
const FINDER_MODULES: u8 = 7;
const BRACKET_GAP: f32 = 16.0;
const BRACKET_ARM: f32 = 30.0;
const BRACKET_WIDTH: f32 = 4.0;
/// The eyes' corner radius, concentric with the brackets one gap further out.
const EYE_RADIUS: f32 = RADIUS_LARGE - BRACKET_GAP;
/// The skeleton's modules per side: a version-2 code, what a LAN page such as `http://192.168.1.20`
/// encodes to, so the code arriving in its place keeps the eyes where the skeleton drew them.
const SKELETON_MODULES: i16 = 25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QrCard<'a> {
    /// `None` while there is nothing to encode yet: the card draws its skeleton.
    pub payload: Option<&'a str>,
    /// The card's side, brackets included.
    pub size: f32,
}

impl QrCard<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        canvas(
            props!(width: self.size, height: self.size),
            self.draws(theme),
        )
    }

    /// The code's modules, eyes and brackets; nothing for a payload too long to encode.
    fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let Some(payload) = self.payload else {
            let grid = Grid::fit(SKELETON_MODULES, self.size);
            let bone = scheme.surface_container_highest;
            let mut draws = eyes(&grid, bone, scheme.surface);
            draws.extend(brackets(&grid, bone));
            return draws;
        };
        let Ok(code) = QrCode::encode_text(payload, ECC) else {
            return Vec::new();
        };
        let grid = Grid::fit(modules_per_side(&code), self.size);
        let light = scheme.on_surface;
        let mut draws = modules(&code, &grid, light);
        draws.extend(eyes(&grid, light, scheme.surface));
        draws.extend(brackets(&grid, theme.accent.primary_container));
        draws
    }
}

/// The card around a code the host encodes with `Draw::qr`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostQrCard<'a> {
    pub payload: &'a str,
    /// The card's side, brackets included.
    pub size: f32,
}

impl HostQrCard<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        canvas(
            props!(width: self.size, height: self.size),
            self.draws(theme),
        )
    }

    fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let style = QrStyle {
            dark: scheme.on_surface,
            light: scheme.surface,
            quiet_zone: QUIET_ZONE_MODULES,
        };
        let mut draws = vec![Draw::qr(0.0, 0.0, self.size, self.payload, style)];
        draws.extend(brackets_around(
            BRACKET_WIDTH,
            self.size - 2.0 * BRACKET_WIDTH,
            theme.accent.primary_container,
        ));
        draws
    }
}

/// A code's modules per side, from its version: 21 at version 1, four more for each after.
fn modules_per_side(code: &QrCode) -> i16 {
    17 + 4 * i16::from(code.version().value())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Module {
    row: i16,
    col: i16,
}

/// Where the code's modules fall in the card.
struct Grid {
    /// Modules per side.
    count: i16,
    module: f32,
    /// The code's top-left corner, past the quiet zone.
    origin: f32,
    /// The code's width and height, quiet zone left out.
    side: f32,
}

impl Grid {
    fn fit(count: i16, size: f32) -> Self {
        let modules = f32::from(count);
        let with_quiet_zone = size / (modules + 2.0 * f32::from(QUIET_ZONE_MODULES));
        // Small modules leave a quiet zone narrower than the brackets need; keep room for them.
        let margin =
            (with_quiet_zone * f32::from(QUIET_ZONE_MODULES)).max(BRACKET_GAP + BRACKET_WIDTH);
        Self {
            count,
            module: (size - 2.0 * margin) / modules,
            origin: margin,
            side: size - 2.0 * margin,
        }
    }

    /// Module boundary `index` along either axis, on a whole pixel,
    /// so neighbours abut without seams.
    fn edge(&self, index: i16) -> f32 {
        (self.origin + self.module * f32::from(index)).round()
    }

    /// The top-left module of each eye.
    fn finders(&self) -> [Module; 3] {
        let far = self.count - i16::from(FINDER_MODULES);
        [
            Module { row: 0, col: 0 },
            Module { row: 0, col: far },
            Module { row: far, col: 0 },
        ]
    }

    fn in_finder(&self, module: Module) -> bool {
        let span = i16::from(FINDER_MODULES);
        self.finders().iter().any(|eye| {
            (eye.row..eye.row + span).contains(&module.row)
                && (eye.col..eye.col + span).contains(&module.col)
        })
    }
}

/// The light modules outside the eyes, merged into runs along each row.
fn modules(code: &QrCode, grid: &Grid, color: Color) -> Vec<Draw> {
    let lit = |row, col| {
        let module = Module { row, col };
        code.get_module(i32::from(module.col), i32::from(module.row)) && !grid.in_finder(module)
    };
    let mut draws = Vec::new();
    for row in 0..grid.count {
        let (top, bottom) = (grid.edge(row), grid.edge(row + 1));
        let mut col = 0;
        while col < grid.count {
            if !lit(row, col) {
                col += 1;
                continue;
            }
            let start = col;
            while col < grid.count && lit(row, col) {
                col += 1;
            }
            let (left, right) = (grid.edge(start), grid.edge(col));
            draws.push(Draw::Rect {
                x: left,
                y: top,
                w: right - left,
                h: bottom - top,
                fill: Fill::Solid(color),
            });
        }
    }
    draws
}

/// Each eye: a rounded 7 × 7 square, a 5 × 5 hole in the surface, and a 3 × 3 core.
fn eyes(grid: &Grid, light: Color, surface: Color) -> Vec<Draw> {
    let square = |top: i16, left: i16, span: i16, color: Color| Draw::Rect {
        x: grid.edge(left),
        y: grid.edge(top),
        w: grid.edge(left + span) - grid.edge(left),
        h: grid.edge(top + span) - grid.edge(top),
        fill: Fill::Solid(color),
    };
    let span = i16::from(FINDER_MODULES);
    grid.finders()
        .into_iter()
        .flat_map(
            |Module {
                 row: top,
                 col: left,
             }| {
                let side = grid.edge(left + span) - grid.edge(left);
                let mut draws = rounded_rect(
                    grid.edge(left),
                    grid.edge(top),
                    side,
                    side,
                    Radii::new(EYE_RADIUS),
                    light,
                );
                draws.push(square(top + 1, left + 1, span - 2, surface));
                draws.push(square(top + 2, left + 2, span - 4, light));
                draws
            },
        )
        .collect()
}

/// An L at each corner, `BRACKET_GAP` out from the modules, its rounding concentric with the eyes'.
fn brackets(grid: &Grid, color: Color) -> Vec<Draw> {
    brackets_around(
        grid.origin - BRACKET_GAP,
        grid.side + 2.0 * BRACKET_GAP,
        color,
    )
}

/// An L at each corner of the square `side` wide whose top-left corner is at (`near`, `near`).
fn brackets_around(near: f32, side: f32, color: Color) -> Vec<Draw> {
    let arm = BRACKET_ARM.max(RADIUS_LARGE);
    corners((near, near), side, side, Radii::new(RADIUS_LARGE))
        .into_iter()
        .flat_map(|corner| {
            let (out_x, out_y) = corner.outward();
            // Each arm runs on from an end of the arc, along the edge that end lies on.
            let back = corner.radius - arm;
            let [from, to] = corner.ends().map(|((x, y), (nx, _))| {
                if nx.abs() > 0.5 {
                    (x, corner.centre.1 + out_y * back)
                } else {
                    (corner.centre.0 + out_x * back, y)
                }
            });
            let mut points = vec![from];
            points.extend(corner.arc());
            points.push(to);
            let cap = |(cx, cy): (f32, f32)| Draw::Circle {
                cx,
                cy,
                r: BRACKET_WIDTH / 2.0,
                fill: Fill::Solid(color),
            };
            [
                Draw::Path {
                    points,
                    paint: PathPaint::Stroke {
                        color,
                        width: BRACKET_WIDTH,
                        dash: None,
                    },
                    closed: false,
                    interpolation: Interpolation::Linear,
                },
                cap(from),
                cap(to),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests;
