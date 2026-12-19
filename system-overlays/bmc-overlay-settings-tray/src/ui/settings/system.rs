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

//! Settings › System: the Deck, and the row that asks before it restarts the Deck.

use bmc_forge_ui::list::{RowForm, RowSize, Trailing};
use bmc_forge_ui::{Availability, ListGroup, ListRow, TypeRole};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{
    CrossAlign, Draw, Node, Span, SvgId, TRANSPARENT, TextStyle, canvas, col, props, row,
};
use bmc_system_overlay::RestartDeclined;

use super::SettingsScreen;
use crate::icons::DECK_ABOUT;

const PRODUCT_NAME_SIZE: u32 = 40;
/// From the pane's top and left edges to the drawing.
const DRAWING_INSET_TOP: f32 = 36.0;
const DRAWING_INSET_LEFT: f32 = 24.0;
const DRAWING_WIDTH: f32 = 220.0;
/// Between the drawing and the name beside it.
const DRAWING_GAP: f32 = 56.0;
/// From the pane's top to the Restart row.
const RESTART_TOP: f32 = 220.0;

/// The Restart row, which asks before it restarts the Deck.
pub const RESTART_KEY: &str = "settings_restart";

/// What the Restart row says under its title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RestartHint {
    #[default]
    Rest,
    /// The restart was confirmed and the Deck has not gone down for a while.
    Restarting,
    /// bmc refused the restart and said why.
    Declined(RestartDeclined),
    /// bmc refused for a reason the tray has no words for, or never answered.
    Failed,
    /// This compositor cannot restart the Deck from the tray.
    Unavailable,
}

/// The drawing and the icon the System page shows, as the renderer registered them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SystemIcons {
    pub deck: Option<SvgId>,
    pub restart: Option<SvgId>,
}

/// What the System page shows besides the product name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemView {
    pub hint: RestartHint,
    pub icons: SystemIcons,
}

pub(super) fn page(screen: &SettingsScreen<'_>, width: f32) -> Node {
    let view = screen.system;
    let theme = screen.theme;
    let scheme = &theme.scheme;
    let (drawing_width, drawing_height) = drawing_size();
    let mut name_style = TypeRole::DISPLAY.style(scheme.on_surface);
    name_style.size = PRODUCT_NAME_SIZE;
    let words = col(
        props!(),
        screen.product_name.map(|name| paragraph(name_style, name)),
    );
    let about = row(
        props!(height: drawing_height, cross_align: CrossAlign::Center),
        [
            col(props!(width: DRAWING_INSET_LEFT), []),
            canvas(
                props!(width: drawing_width, height: drawing_height),
                [Draw::svg_id(
                    0.0,
                    0.0,
                    drawing_width,
                    drawing_height,
                    view.icons.deck,
                    TRANSPARENT,
                )
                .with_anti_alias()],
            ),
            col(props!(width: DRAWING_GAP), []),
            words,
        ],
    );
    let title = format_message!(
        screen.intl,
        default_message: "Restart",
        description: "Settings › System, the title of the row that asks before it restarts the Deck",
    );
    let hint = hint_text(view, screen.intl);
    let availability = match view.hint {
        RestartHint::Unavailable | RestartHint::Restarting => Availability::Disabled,
        RestartHint::Rest | RestartHint::Declined(_) | RestartHint::Failed => Availability::Enabled,
    };
    let action = ListGroup {
        rows: vec![ListRow {
            icon: view.icons.restart,
            title: &title,
            supporting: hint.as_deref(),
            size: RowSize::Compact,
            trailing: Trailing::None,
            availability,
            ripple: screen.ripple(RESTART_KEY),
            key: RESTART_KEY,
            form: RowForm::Content,
        }],
        width,
    };
    col(
        props!(width: width),
        [
            col(props!(height: DRAWING_INSET_TOP), []),
            about,
            col(
                props!(height: RESTART_TOP - DRAWING_INSET_TOP - drawing_height),
                [],
            ),
            action.view(theme),
        ],
    )
}

/// The drawing at its width on the page, its height from the asset's proportions.
fn drawing_size() -> (f32, f32) {
    let (width, height) = DECK_ABOUT.viewbox();
    (DRAWING_WIDTH, DRAWING_WIDTH * height / width)
}

fn paragraph(base_style: TextStyle, words: &str) -> Node {
    Node::Paragraph {
        props: props!(),
        base_style,
        spans: vec![Span::plain(words)],
    }
}

fn hint_text(view: &SystemView, intl: &Intl) -> Option<String> {
    let declined = match &view.hint {
        RestartHint::Declined(declined) => crate::declined_words(declined, intl),
        RestartHint::Rest
        | RestartHint::Restarting
        | RestartHint::Failed
        | RestartHint::Unavailable => None,
    };
    let hint = match (&view.hint, declined) {
        (RestartHint::Rest, _) => return None,
        (RestartHint::Restarting, _) => format_message!(
            intl,
            default_message: "Restarting…",
            description: "Settings › System, under Restart once the restart was confirmed, while the Deck goes down",
        ),
        (RestartHint::Declined(_), Some(reason)) => format_message!(
            intl,
            default_message: "Can't restart now: {reason}",
            description: "Settings › System, under Restart for a few seconds after the Deck refused to restart; reason is the Deck's own sentence, such as An upgrade is in progress",
            values: { reason: reason },
        ),
        (RestartHint::Declined(_) | RestartHint::Failed, _) => format_message!(
            intl,
            default_message: "Couldn't restart. Try again.",
            description: "Settings › System, under Restart for a few seconds after the Deck did not restart",
        ),
        (RestartHint::Unavailable, _) => format_message!(
            intl,
            default_message: "Not available on this Deck",
            description: "Settings › System, under Restart on a Deck whose system cannot restart it from here",
        ),
    };
    Some(hint)
}
