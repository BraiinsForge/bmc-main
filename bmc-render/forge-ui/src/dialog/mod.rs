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

//! A centred dialog over a darkened page, inside the caller's own viewport.
//!
//! A tap answers to the region painted on top:
//! the scrim over the page takes every tap the panel does not,
//! and the panel's buttons lie over the panel.
//! The host keeps one region per key, so the scrim and the panel register keys of their own,
//! made from [`Dialog::key`], and a second dialog stacks over the whole of the first.
//!
//! It holds no state: the caller builds it every frame while it is open,
//! stacks a second one by passing the first's result as the page,
//! and closes it by no longer calling [`Dialog::view`].

use std::f32::consts::SQRT_2;

use bmc_ui::{Node, PropsData, ViewportShape, center, col, props, row, spacer, text, touchable};

use crate::layout::over_the_whole;
use crate::shape::{RADIUS_EXTRA_LARGE, RADIUS_LARGE};
use crate::{PillButton, Theme, TypeRole};

#[cfg(test)]
mod tests;

/// Starts the keys of a dialog's own regions, where a tap does nothing:
/// the panel, so a tap on its padding is not "outside",
/// and the scrim when the dialog has no outside key.
const INERT_KEY_PREFIX: &str = "forge-ui.dialog.";

/// Whether `key` is one of a dialog's own regions, which the caller ignores.
#[must_use]
pub fn is_inert(key: &str) -> bool {
    key.starts_with(INERT_KEY_PREFIX)
}

const MAX_WIDTH: f32 = 560.0;
const TITLE_GAP: f32 = 16.0;
const ACTIONS_GAP: f32 = 24.0;
const BUTTON_GAP: f32 = 12.0;

/// The space the dialog draws in: an overlay's full screen, or a widget's own tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub shape: ViewportShape,
}

/// How much room the dialog takes, from its viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogSize {
    /// A panel at most 560 wide, at least 24 from the viewport's edges.
    Regular,
    /// Tighter padding and smaller type, at least 12 from the edges.
    Compact,
    /// The whole viewport, square-cornered.
    Fill,
}

/// The smallest viewport the sizes table gives Regular (BMM101).
const REGULAR_MIN_VIEWPORT: (f32, f32) = (480.0, 320.0);
/// Between the widest viewport the table fills (BMM100, 320)
/// and the narrowest it gives Compact (Deck Medium, 638).
const COMPACT_MIN_WIDTH: f32 = 400.0;
/// The height a control under the text adds: a label wrapped to two lines beside a switch.
const CONTROL_ROOM: f32 = 80.0;

impl DialogSize {
    /// Creates the size the sizes table gives `viewport`.
    #[must_use]
    pub fn from_viewport(viewport: Viewport) -> Self {
        let (min_width, min_height) = REGULAR_MIN_VIEWPORT;
        match viewport.shape {
            ViewportShape::Round => Self::Compact,
            ViewportShape::Rectangular
                if viewport.width >= min_width && viewport.height >= min_height =>
            {
                Self::Regular
            }
            ViewportShape::Rectangular if viewport.width >= COMPACT_MIN_WIDTH => Self::Compact,
            ViewportShape::Rectangular => Self::Fill,
        }
    }

    /// The size a dialog with a control under its text takes:
    /// a rectangle shorter than Regular's least height with [`CONTROL_ROOM`] more takes Fill,
    /// as neither Regular's nor Compact's margin and padding leave room there
    /// for three lines of text over a two-line label.
    #[must_use]
    pub fn with_control(viewport: Viewport) -> Self {
        let (_, min_height) = REGULAR_MIN_VIEWPORT;
        match (Self::from_viewport(viewport), viewport.shape) {
            (Self::Regular | Self::Compact, ViewportShape::Rectangular)
                if viewport.height < min_height + CONTROL_ROOM =>
            {
                Self::Fill
            }
            (size, ViewportShape::Rectangular | ViewportShape::Round) => size,
        }
    }

    /// The dialog title's type, for a form that draws its own header.
    #[must_use]
    pub fn title_role(self) -> TypeRole {
        self.look().title
    }

    /// The dialog text's type, for a control that words itself as the text does.
    #[must_use]
    pub fn body_role(self) -> TypeRole {
        self.look().body
    }

    fn look(self) -> Look {
        match self {
            Self::Regular => Look {
                padding: 40.0,
                margin: 24.0,
                title: TypeRole::HEADLINE,
                body: TypeRole::BODY_SMALL,
                radius: RADIUS_EXTRA_LARGE,
            },
            Self::Compact => Look {
                padding: 24.0,
                margin: 12.0,
                title: TypeRole::TITLE,
                body: TypeRole::CAPTION,
                radius: RADIUS_LARGE,
            },
            Self::Fill => Look {
                padding: 20.0,
                margin: 0.0,
                title: TypeRole::TITLE,
                body: TypeRole::CAPTION,
                radius: 0.0,
            },
        }
    }
}

struct Look {
    padding: f32,
    margin: f32,
    title: TypeRole,
    body: TypeRole,
    radius: f32,
}

#[derive(Clone, Debug)]
pub enum DialogBody<'a> {
    /// A question or a notice, wrapped within the panel.
    Text(&'a str),
    /// [`Self::Text`] with a control under it, just above the actions, such as a switch and its label.
    /// The panel fits both as it fits text alone, in [`DialogSize::with_control`].
    TextAndControl { text: &'a str, control: Node },
    /// The caller's own content, in a panel of the stated outer size;
    /// the caller builds it only where that size fits.
    /// `content` lies over the whole area under the title, the actions' row included,
    /// so it may place something beside the actions, which keep to the first `actions_width` px.
    /// Without a title, the content starts at the top padding edge and draws its own header,
    /// in [`DialogSize::title_role`] to match.
    Form {
        content: Node,
        size: (f32, f32),
        actions_width: f32,
    },
}

/// The dialog's text is not measured, since a widget cannot:
/// its size comes from the viewport alone, so the caller keeps the text short enough for that size.
/// The title wraps freely, and actions that do not fit on one row wrap,
/// the dismissing one landing on top.
#[derive(Clone, Debug)]
pub struct Dialog<'a> {
    /// Names the dialog, uniquely among the dialogs open at once:
    /// its panel's and scrim's keys are made from it.
    pub key: &'a str,
    pub title: Option<&'a str>,
    pub body: DialogBody<'a>,
    /// At the far left of the actions' row, such as a form's Delete.
    pub leading: Option<PillButton<'a>>,
    /// At the right, the dismissing one (tonal) left of the confirming one (filled).
    pub actions: Vec<PillButton<'a>>,
    /// The key a tap outside the panel sends; `None` when such a tap does nothing.
    /// A panel over the whole viewport leaves no outside, so it never sends.
    pub outside_key: Option<&'a str>,
}

impl Dialog<'_> {
    /// `page` under a scrim that takes every tap the panel does not, and the dialog over it.
    /// It opens at once: a fade would redraw the whole page under it on every step.
    #[must_use]
    pub fn view(&self, theme: &Theme, page: Node, viewport: Viewport) -> Node {
        let scrim = Node::Canvas {
            props: PropsData {
                background: theme.scheme.scrim,
                ..over_the_whole()
            },
            touch_key: Some(
                self.outside_key
                    .filter(|_| self.leaves_an_outside(viewport))
                    .map_or_else(|| self.inert_key("scrim"), str::to_owned),
            ),
            draws: Vec::new(),
        };
        col(
            props!(width: viewport.width, height: viewport.height),
            [page, scrim, self.panel(theme, viewport)],
        )
    }

    fn inert_key(&self, region: &str) -> String {
        format!("{INERT_KEY_PREFIX}{}.{region}", self.key)
    }

    /// Whether the panel leaves part of the viewport uncovered.
    fn leaves_an_outside(&self, viewport: Viewport) -> bool {
        match self.body {
            DialogBody::Text(_) | DialogBody::TextAndControl { .. } => {
                self.size(viewport) != DialogSize::Fill
            }
            DialogBody::Form {
                size: (width, height),
                ..
            } => width < viewport.width || height < viewport.height,
        }
    }

    fn size(&self, viewport: Viewport) -> DialogSize {
        match self.body {
            DialogBody::TextAndControl { .. } => DialogSize::with_control(viewport),
            DialogBody::Text(_) | DialogBody::Form { .. } => DialogSize::from_viewport(viewport),
        }
    }

    fn panel(&self, theme: &Theme, viewport: Viewport) -> Node {
        let size = self.size(viewport);
        let look = size.look();
        let scheme = &theme.scheme;
        let title = self
            .title
            .map(|title| text(title, look.title.style(scheme.on_surface)));
        let mut panel = props!(
            padding: look.padding,
            background: scheme.surface_container,
            border_radius: look.radius,
        );
        // First, so the panel's own controls lie over it: a tap answers to the region on top.
        let mut children = vec![touchable(&self.inert_key("panel"), over_the_whole(), [])];
        match &self.body {
            DialogBody::Text(body) | DialogBody::TextAndControl { text: body, .. } => {
                panel.gap = ACTIONS_GAP;
                size_text_panel(&mut panel, size, viewport);
                let body = text(*body, look.body.style(scheme.on_surface_variant));
                let control = match &self.body {
                    DialogBody::TextAndControl { control, .. } => Some(control.clone()),
                    DialogBody::Text(_) | DialogBody::Form { .. } => None,
                };
                children.push(col(
                    props!(gap: TITLE_GAP, flex: 1),
                    title.into_iter().chain([body]).chain(control),
                ));
                children.push(self.actions_row(theme, props!()));
            }
            DialogBody::Form {
                content,
                size: (width, height),
                actions_width,
            } => {
                panel.gap = TITLE_GAP;
                panel.width = *width;
                panel.height = *height;
                children.extend(title);
                let actions = props!(inset_left: 0.0, inset_bottom: 0.0, width: *actions_width);
                children.push(col(
                    props!(flex: 1),
                    [
                        col(over_the_whole(), [content.clone()]),
                        self.actions_row(theme, actions),
                    ],
                ));
            }
        }
        let over_the_viewport = size == DialogSize::Fill
            && matches!(
                self.body,
                DialogBody::Text(_) | DialogBody::TextAndControl { .. }
            );
        if over_the_viewport {
            col(panel, children)
        } else {
            center(over_the_whole(), [col(panel, children)])
        }
    }

    /// bmc-render's layout centres every wrapping row whatever its `justify_content`,
    /// so a spacer takes the free space and pushes the actions to the right instead.
    fn actions_row(&self, theme: &Theme, mut props: PropsData) -> Node {
        props.gap = BUTTON_GAP;
        props.wrap = true;
        let container = theme.scheme.surface_container;
        let leading = self
            .leading
            .iter()
            .map(|leading| leading.view_on(theme, container));
        let actions = self
            .actions
            .iter()
            .map(|action| action.view_on(theme, container));
        row(props, leading.chain([spacer(1.0)]).chain(actions))
    }
}

/// Sizes a text dialog's panel: Fill lies over the whole viewport, the others keep their margin,
/// and in a round viewport they fit the square inscribed in it.
fn size_text_panel(panel: &mut PropsData, size: DialogSize, viewport: Viewport) {
    let margin = size.look().margin;
    match (size, viewport.shape) {
        (DialogSize::Fill, _) => {
            panel.inset_top = 0.0;
            panel.inset_right = 0.0;
            panel.inset_bottom = 0.0;
            panel.inset_left = 0.0;
        }
        (DialogSize::Regular | DialogSize::Compact, ViewportShape::Round) => {
            let side = viewport.width.min(viewport.height) / SQRT_2;
            panel.width = side.min(MAX_WIDTH);
            panel.max_height = side;
        }
        (DialogSize::Regular | DialogSize::Compact, ViewportShape::Rectangular) => {
            panel.width = (viewport.width - 2.0 * margin).min(MAX_WIDTH);
            panel.max_height = viewport.height - 2.0 * margin;
        }
    }
}
