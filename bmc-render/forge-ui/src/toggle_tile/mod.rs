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

use bmc_ui::{
    Color, CrossAlign, Draw, Node, PropsData, Span, TextOverflow, TextStyle, canvas, col, props,
    row, touchable,
};

use crate::icons::IconPair;
use crate::motion::{RippleSample, Shake};
use crate::paint::glyph;
use crate::shape::RADIUS_LARGE;
use crate::state::{Availability, Toggle};
use crate::theme::DISABLED_STRENGTH;
use crate::tile_body::{HoldRing, TileBody};
use crate::{Scheme, Theme, TypeRole};

pub const HEIGHT: f32 = 104.0;
const ICON_SIZE: f32 = 32.0;
const ICON_CENTRE_X: f32 = 50.0;
const TEXT_X: f32 = 92.0;
const END_PADDING: f32 = 20.0;
const LINE_GAP: f32 = 2.0;
/// A hold's hint at rest, dimmer than the title, so a hold let go early can light it,
/// yet still 3:1 on the accent's fill.
const HINT_AT_REST: f32 = 0.7;
/// A disabled tile's reason at rest, as dim as the rest of the tile.
const REASON_AT_REST: f32 = DISABLED_STRENGTH;

/// What the tile does under a finger: one action per control, never both.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Action {
    #[default]
    Tap,
    /// The ring's progress while it shows.
    Hold { ring: Option<f32> },
}

/// The press feedback of one frame, sampled from the caller's motion values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TileFeedback {
    pub ripple: Option<RippleSample>,
    pub shake: Option<Shake>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleTile<'a> {
    pub icons: IconPair,
    pub title: &'a str,
    pub state: Toggle,
    /// The bold word under the title: "On" or "Off", "Turning on…" while pending,
    /// a disabled tile's reason, or a hold tile's hint.
    pub status: &'a str,
    /// Set after the status word, as "· detail".
    pub detail: Option<&'a str>,
    pub action: Action,
    pub availability: Availability,
    pub feedback: TileFeedback,
    pub key: &'a str,
    pub width: f32,
}

impl ToggleTile<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let shake_offset = self.feedback.shake.map_or(0.0, |shake| shake.offset());
        let tile = row(
            props!(
                inset_top: 0.0,
                inset_left: shake_offset,
                width: self.width,
                height: HEIGHT,
                cross_align: CrossAlign::Center,
            ),
            [
                canvas(over_the_whole_tile(), self.body(theme)),
                space(ICON_CENTRE_X - ICON_SIZE / 2.0),
                canvas(
                    props!(width: ICON_SIZE, height: ICON_SIZE),
                    [glyph(
                        self.icons.for_state(self.state),
                        (ICON_SIZE / 2.0, ICON_SIZE / 2.0),
                        ICON_SIZE,
                        self.content(theme),
                    )],
                ),
                space(TEXT_X - ICON_CENTRE_X - ICON_SIZE / 2.0),
                col(
                    props!(width: self.width - TEXT_X - END_PADDING, gap: LINE_GAP),
                    [self.title_line(theme), self.status_line(theme)],
                ),
                space(END_PADDING),
                touchable(self.key, over_the_whole_tile(), Vec::<Draw>::new()),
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
            radius: RADIUS_LARGE,
            fill: Some(self.availability.paint(&theme.scheme, fill)),
            ripple: self.feedback.ripple.filter(|_| enabled),
            ring: match self.action {
                Action::Hold { ring } => ring,
                Action::Tap => None,
            }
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
        let at_rest = match (self.availability, self.action) {
            (Availability::Disabled, _) => REASON_AT_REST,
            (Availability::Enabled, Action::Hold { ring: None }) => HINT_AT_REST,
            (Availability::Enabled, Action::Hold { ring: Some(_) } | Action::Tap) => 1.0,
        };
        let lit = self.feedback.shake.map_or(0.0, |shake| shake.emphasis());
        let strength = at_rest + (1.0 - at_rest) * lit;
        let mut spans = vec![Span::plain(self.status)];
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

/// One line of text that ends in "…" rather than wrapping.
fn line(mut style: TextStyle, spans: Vec<Span>) -> Node {
    style.text_overflow = TextOverflow::Ellipsis;
    Node::Paragraph {
        props: PropsData::default(),
        base_style: style,
        spans,
    }
}

fn over_the_whole_tile() -> PropsData {
    props!(inset_top: 0.0, inset_right: 0.0, inset_bottom: 0.0, inset_left: 0.0)
}

fn space(width: f32) -> Node {
    col(props!(width: width), [])
}

#[cfg(test)]
mod tests;
