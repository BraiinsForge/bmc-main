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

//! A tile that switches something on and off, or acts on a hold:
//! an icon, a title, and a bold status word with an optional detail.
//!
//! The body is one canvas, since the caller gives the tile its width.
//! The words are laid out by the host over it, so a long title ends in "…"
//! and the detail follows the status word without measuring either.

use bmc_ui::{Color, CrossAlign, Draw, Node, Span, canvas, col, props, row};

use crate::icons::IconPair;
use crate::layout::{hit_area, icon_slot, line, over_the_whole, space};
use crate::motion::{HoldSample, RippleSample, ShakeSample};
use crate::shape::RADIUS_LARGE;
use crate::shape::Radii;
use crate::state::{Availability, Toggle};
use crate::theme::DISABLED_STRENGTH;
use crate::tile_body::{HoldRing, TileBody};
use crate::{Scheme, Theme, TypeRole};

pub const HEIGHT: f32 = 104.0;
pub(crate) const ICON_SIZE: f32 = 32.0;
pub(crate) const ICON_CENTRE_X: f32 = 50.0;
pub(crate) const TEXT_X: f32 = 92.0;
const END_PADDING: f32 = 20.0;
pub(crate) const LINE_GAP: f32 = 2.0;
/// A hold's hint at rest, dimmer than the title, so a hold let go early can light it,
/// yet still 4.5:1 on the accent's fill and on grey.
const HINT_AT_REST: f32 = 0.7;
/// A disabled tile's reason at rest, as dim as the rest of the tile.
const REASON_AT_REST: f32 = DISABLED_STRENGTH;

/// The bold line under the title, and how strongly it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status<'a> {
    /// Words at full strength: "On", "Off", "Turning on…", a hold's countdown, "Restarting…".
    Plain(&'a str),
    /// A hint at rest, such as "Hold to restart": dimmed into the tile's fill,
    /// lit while a hold let go early shakes.
    Hint(&'a str),
}

/// The press feedback of one frame, sampled from the caller's motion values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TileFeedback {
    pub ripple: Option<RippleSample>,
    pub shake: Option<ShakeSample>,
    /// A hold under way, from the finger landing until its motion has settled.
    pub hold: Option<HoldSample>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleTile<'a> {
    pub icons: IconPair,
    pub title: &'a str,
    pub state: Toggle,
    pub status: Status<'a>,
    /// Set after the status word, as "· detail".
    pub detail: Option<&'a str>,
    pub availability: Availability,
    pub feedback: TileFeedback,
    pub key: &'a str,
    pub width: f32,
}

impl ToggleTile<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let shake_offset = self.feedback.shake.map_or(0.0, |shake| shake.offset);
        let tile = row(
            props!(
                inset_top: 0.0,
                inset_left: shake_offset,
                width: self.width,
                height: HEIGHT,
                cross_align: CrossAlign::Center,
            ),
            [
                canvas(over_the_whole(), self.body(theme)),
                space(ICON_CENTRE_X - ICON_SIZE / 2.0),
                icon_slot(
                    self.icons.for_state(self.state),
                    ICON_SIZE,
                    self.content(theme),
                ),
                space(TEXT_X - ICON_CENTRE_X - ICON_SIZE / 2.0),
                col(
                    props!(width: self.width - TEXT_X - END_PADDING, gap: LINE_GAP),
                    [self.title_line(theme), self.status_line(theme)],
                ),
                space(END_PADDING),
                hit_area(self.key),
            ],
        );
        // A fixed slot, so a shaking tile moves inside it rather than pushing its neighbours.
        col(props!(width: self.width, height: HEIGHT), [tile])
    }

    fn body(&self, theme: &Theme) -> Vec<Draw> {
        // On the accent fill, the ring takes the colour of what lies on it.
        let ring = match self.state {
            Toggle::On => theme.accent.on_primary_container,
            Toggle::Off => theme.accent.primary_container,
        };
        let fill = self.fill(theme);
        let enabled = self.availability == Availability::Enabled;
        TileBody {
            width: self.width,
            height: HEIGHT,
            radii: Radii::new(RADIUS_LARGE),
            fill: Some(self.availability.paint(&theme.scheme, fill)),
            ripple: self.feedback.ripple.filter(|_| enabled),
            ring: self
                .feedback
                .hold
                .and_then(|hold| hold.ring)
                .filter(|_| enabled)
                .map(|progress| HoldRing {
                    icon_centre: (ICON_CENTRE_X, HEIGHT / 2.0),
                    icon_size: ICON_SIZE,
                    progress,
                    color: ring,
                }),
        }
        .draws(theme)
    }

    fn fill(&self, theme: &Theme) -> Color {
        match self.state {
            Toggle::On => theme.accent.primary_container,
            Toggle::Off => theme.scheme.surface_container_highest,
        }
    }

    /// The icon's and the title's colour.
    fn content(&self, theme: &Theme) -> Color {
        let color = match self.state {
            Toggle::On => theme.accent.on_primary_container,
            Toggle::Off => theme.scheme.on_surface,
        };
        self.availability.paint(&theme.scheme, color)
    }

    fn title_line(&self, theme: &Theme) -> Node {
        line(
            TypeRole::TITLE.style(self.content(theme)),
            vec![Span::plain(self.title)],
        )
    }

    fn status_line(&self, theme: &Theme) -> Node {
        let scheme = &theme.scheme;
        let (word, detail) = match self.state {
            Toggle::On => (
                theme.accent.on_primary_container,
                theme.accent.on_primary_container,
            ),
            Toggle::Off => (scheme.on_surface, scheme.on_surface_variant),
        };
        let (at_rest, text) = match (self.availability, self.status) {
            (Availability::Disabled, Status::Plain(text) | Status::Hint(text)) => {
                (REASON_AT_REST, text)
            }
            (Availability::Enabled, Status::Hint(text)) => (HINT_AT_REST, text),
            (Availability::Enabled, Status::Plain(text)) => (1.0, text),
        };
        let lit = self.feedback.shake.map_or(0.0, |shake| shake.emphasis);
        let strength = at_rest + (1.0 - at_rest) * lit;
        let mut spans = vec![Span::plain(text)];
        if let Some(text) = self.detail {
            spans.push(Span {
                weight: Some(TypeRole::CAPTION.weight),
                size: Some(TypeRole::CAPTION.size),
                color: Some(self.availability.paint(scheme, detail)),
                ..Span::plain(format!(" · {text}"))
            });
        }
        // A disabled tile fades whole towards the surface; an enabled one's hint dims into its own fill.
        let backdrop = match self.availability {
            Availability::Disabled => scheme.surface,
            Availability::Enabled => self.fill(theme),
        };
        let word = Scheme::faded_over(backdrop, word, strength);
        line(TypeRole::TITLE.style(word), spans)
    }
}

#[cfg(test)]
mod tests;
