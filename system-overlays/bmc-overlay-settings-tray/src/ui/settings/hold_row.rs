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

//! A full-width row that acts after a hold: its icon disc takes the ring,
//! and the hint under its title says what the hold does and how far it is.

use bmc_forge_ui::motion::RippleSample;
use bmc_forge_ui::shape::{RADIUS_LARGE, Radii};
use bmc_forge_ui::tile_body::{HoldRing, TileBody};
use bmc_forge_ui::{Availability, Theme, TypeRole};
use bmc_render::ui::{
    CrossAlign, Draw, FontWeight, Node, SvgId, canvas, col, props, row, touchable,
};

use crate::ui::parts::line;

const DISC: f32 = 48.0;
const DISC_CENTRE_X: f32 = 52.0;
const ICON: f32 = 24.0;
const TEXT_X: f32 = 100.0;
const END_PADDING: f32 = 24.0;
/// The hint is drawn bold once it is lit at least this much.
const BOLD_FROM: f32 = 0.5;

/// What a hold has got to, as the row draws it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HoldFeedback {
    /// How full the ring around the disc is, while it shows.
    pub ring: Option<f32>,
    /// How far sideways the row is shaken, in pixels.
    pub shake: f32,
    /// How lit the hint is, from 0 (at rest) to 1 (full strength).
    pub lit: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoldRow<'a> {
    pub icon: Option<SvgId>,
    pub title: &'a str,
    pub hint: &'a str,
    pub feedback: HoldFeedback,
    pub availability: Availability,
    /// The press under the finger. A disabled row shows none.
    pub ripple: Option<RippleSample>,
    pub key: &'a str,
    pub width: f32,
    pub height: f32,
}

impl HoldRow<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let scheme = &theme.scheme;
        let paint = |color| self.availability.paint(scheme, color);
        let hint_color = paint(
            scheme
                .on_surface_variant
                .mix(scheme.on_surface, self.feedback.lit.clamp(0.0, 1.0)),
        );
        let mut hint_style = TypeRole::CAPTION.style(hint_color);
        if self.feedback.lit >= BOLD_FROM {
            hint_style.weight = FontWeight::BOLD;
        }
        let words = col(
            props!(width: self.width - TEXT_X - END_PADDING),
            [
                line(TypeRole::TITLE.style(paint(scheme.on_surface)), self.title),
                line(hint_style, self.hint),
            ],
        );
        let body = row(
            props!(
                inset_top: 0.0,
                inset_left: self.feedback.shake,
                width: self.width,
                height: self.height,
                cross_align: CrossAlign::Center,
            ),
            [
                canvas(
                    props!(inset_top: 0.0, inset_left: 0.0, width: self.width, height: self.height),
                    self.draws(theme),
                ),
                col(props!(width: TEXT_X), []),
                words,
                touchable(
                    self.key,
                    props!(inset_top: 0.0, inset_left: 0.0, width: self.width, height: self.height),
                    Vec::<Draw>::new(),
                ),
            ],
        );
        col(props!(width: self.width, height: self.height), [body])
    }

    fn draws(&self, theme: &Theme) -> Vec<Draw> {
        let scheme = &theme.scheme;
        let paint = |color| self.availability.paint(scheme, color);
        let enabled = self.availability == Availability::Enabled;
        let (cx, cy) = (DISC_CENTRE_X, self.height / 2.0);
        let mut draws = TileBody {
            width: self.width,
            height: self.height,
            radii: Radii::new(RADIUS_LARGE),
            fill: Some(paint(scheme.surface_container_low)),
            ripple: self.ripple.filter(|_| enabled),
            ring: self
                .feedback
                .ring
                .filter(|_| enabled)
                .map(|progress| HoldRing {
                    icon_centre: (cx, cy),
                    icon_size: DISC,
                    progress,
                    color: theme.accent.primary_container,
                }),
        }
        .draws(theme);
        draws.push(Draw::circle(
            cx,
            cy,
            DISC / 2.0,
            paint(scheme.surface_container_highest),
        ));
        draws.push(Draw::svg_id(
            cx - ICON / 2.0,
            cy - ICON / 2.0,
            ICON,
            ICON,
            self.icon,
            paint(scheme.on_surface),
        ));
        draws
    }
}
