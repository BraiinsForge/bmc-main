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

//! A row that acts once held, as Reconfigure Wi-Fi and Restart do on a settings page:
//! an icon on a disc the hold ring circles, a title, and a hint under it
//! that says how long to hold, then counts the hold down.
//!
//! It takes the toggle tile's [`Status`] and [`TileFeedback`],
//! so a caller drives a row and a tile from the same motion values.

use bmc_ui::{CrossAlign, Draw, FontWeight, Node, Span, SvgId, canvas, col, props, row};

use crate::layout::{hit_area, line, over_the_whole, space};
use crate::list::RowSize;
use crate::paint::glyph;
use crate::shape::{RADIUS_LARGE, Radii};
use crate::state::Availability;
use crate::tile_body::{HoldRing, TileBody};
use crate::toggle_tile::{Status, TileFeedback};
use crate::{Theme, TypeRole};

/// As tall as a list's tall row, so the two line up on a page.
pub const HEIGHT: f32 = RowSize::Tall.height();
const DISC: f32 = 48.0;
const DISC_CENTRE_X: f32 = 52.0;
const ICON_SIZE: f32 = 24.0;
const TEXT_X: f32 = 100.0;
const END_PADDING: f32 = 24.0;
/// A hint lit at least this much reads bold, as a plain status does.
const BOLD_FROM: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldRow<'a> {
    pub icon: Option<SvgId>,
    pub title: &'a str,
    /// The line under the title: a hint at rest, which a shake lights;
    /// plain while the row is held and once it has acted or failed.
    pub status: Status<'a>,
    pub availability: Availability,
    pub feedback: TileFeedback,
    pub key: &'a str,
    pub width: f32,
}

impl HoldRow<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let shake_offset = self.feedback.shake.map_or(0.0, |shake| shake.offset);
        let body = row(
            props!(
                inset_top: 0.0,
                inset_left: shake_offset,
                width: self.width,
                height: HEIGHT,
                cross_align: CrossAlign::Center,
            ),
            [
                canvas(over_the_whole(), self.body(theme)),
                space(TEXT_X),
                col(
                    props!(width: self.width - TEXT_X - END_PADDING),
                    [self.title_line(theme), self.status_line(theme)],
                ),
                space(END_PADDING),
                hit_area(self.key),
            ],
        );
        // A fixed slot, so a shaking row moves inside it rather than pushing its neighbours.
        col(props!(width: self.width, height: HEIGHT), [body])
    }

    fn body(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let paint = |color| self.availability.paint(scheme, color);
        let enabled = self.availability == Availability::Enabled;
        let centre = (DISC_CENTRE_X, HEIGHT / 2.0);
        let mut draws = TileBody {
            width: self.width,
            height: HEIGHT,
            radii: Radii::new(RADIUS_LARGE),
            fill: Some(paint(scheme.surface_container_low)),
            ripple: self.feedback.ripple.filter(|_| enabled),
            ring: self
                .feedback
                .hold
                .and_then(|hold| hold.ring)
                .filter(|_| enabled)
                .map(|progress| HoldRing {
                    icon_centre: centre,
                    icon_size: DISC,
                    progress,
                    color: theme.accent.primary_container,
                }),
        }
        .draws(theme);
        draws.push(Draw::circle(
            centre.0,
            centre.1,
            DISC / 2.0,
            paint(scheme.surface_container_highest),
        ));
        draws.push(glyph(
            self.icon,
            centre,
            ICON_SIZE,
            paint(scheme.on_surface),
        ));
        draws
    }

    fn title_line(&self, theme: &Theme) -> Node {
        let color = self
            .availability
            .paint(&theme.scheme, theme.scheme.on_surface);
        line(TypeRole::TITLE.style(color), vec![Span::plain(self.title)])
    }

    /// A caption, so a lit hint can turn bold as well as brighter,
    /// where the tile's status, bold already, can only brighten.
    fn status_line(&self, theme: &Theme) -> Node {
        let scheme = &theme.scheme;
        let (text, lit) = match self.status {
            Status::Plain(text) => (text, 1.0),
            Status::Hint(text) => (
                text,
                self.feedback.shake.map_or(0.0, |shake| shake.emphasis),
            ),
        };
        let lit = lit.clamp(0.0, 1.0);
        let color = scheme.on_surface_variant.mix(scheme.on_surface, lit);
        let mut style = TypeRole::CAPTION.style(self.availability.paint(scheme, color));
        if lit >= BOLD_FROM {
            style.weight = FontWeight::BOLD;
        }
        line(style, vec![Span::plain(text)])
    }
}

#[cfg(test)]
mod tests;
