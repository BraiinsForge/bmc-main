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

//! Settings › System: the Deck, its version, and the hold that restarts it.

use bmc_forge_ui::spacing::GAP_SMALL;
use bmc_forge_ui::{Availability, TypeRole};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{
    CrossAlign, Draw, Node, Span, SvgId, TRANSPARENT, TextStyle, canvas, col, props, row,
};

use super::SettingsScreen;
use super::hold_row::{HoldFeedback, HoldRow};
use crate::icons::DECK_ABOUT;

/// The product's name beside the drawing: a brand, the same in every language.
const PRODUCT_NAME: &str = "Braiins Deck";
const PRODUCT_NAME_SIZE: u32 = 40;
/// From the pane's top and left edges to the drawing.
const DRAWING_INSET_TOP: f32 = 36.0;
const DRAWING_INSET_LEFT: f32 = 24.0;
const DRAWING_WIDTH: f32 = 220.0;
/// Between the drawing and the name beside it.
const DRAWING_GAP: f32 = 56.0;
/// From the pane's top to the Restart row.
const RESTART_TOP: f32 = 220.0;
const RESTART_ROW_HEIGHT: f32 = 96.0;

/// Where the Restart hold has got to, as its hint says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RestartHint {
    #[default]
    Rest,
    Holding {
        seconds_left: u64,
    },
    /// The hold completed and the Deck has not gone down for a while.
    Restarting,
    /// bmc refused the restart and said why.
    Declined,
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

/// What the System page shows besides the version.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemView {
    pub hint: RestartHint,
    /// bmc's reason for a declined restart, worded in the tray's language.
    pub declined_reason: Option<String>,
    pub feedback: HoldFeedback,
    pub icons: SystemIcons,
}

pub(super) fn page(screen: &SettingsScreen<'_>, width: f32) -> Node {
    let view = screen.system;
    let theme = screen.theme;
    let scheme = &theme.scheme;
    let (drawing_width, drawing_height) = drawing_size();
    let mut name_style = TypeRole::DISPLAY.style(scheme.on_surface);
    name_style.size = PRODUCT_NAME_SIZE;
    let version = screen.system_version.map(|version| {
        format_message!(
            screen.intl,
            default_message: "System version {version}",
            description: "Settings › System, under the product's name: the installed system version, such as 26.12.0",
            values: { version: version },
        )
    });
    let words = col(
        props!(gap: GAP_SMALL),
        [paragraph(name_style, PRODUCT_NAME)]
            .into_iter()
            .chain(version.map(|version| {
                paragraph(
                    TypeRole::BODY_SMALL.style(scheme.on_surface_variant),
                    &version,
                )
            })),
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
        description: "Settings › System, the title of the row a 5-second hold on restarts the Deck",
    );
    let hint = hint_text(view, screen.intl);
    let availability = match view.hint {
        RestartHint::Unavailable => Availability::Disabled,
        RestartHint::Rest
        | RestartHint::Holding { .. }
        | RestartHint::Restarting
        | RestartHint::Declined
        | RestartHint::Failed => Availability::Enabled,
    };
    // A hold under way or a refusal reads at full strength;
    // a press let go early or refused lights the hint for a moment.
    let lit = match view.hint {
        RestartHint::Holding { .. } | RestartHint::Declined | RestartHint::Failed => 1.0,
        RestartHint::Rest | RestartHint::Restarting | RestartHint::Unavailable => view.feedback.lit,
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
            HoldRow {
                icon: view.icons.restart,
                title: &title,
                hint: &hint,
                feedback: HoldFeedback {
                    lit,
                    ..view.feedback
                },
                availability,
                ripple: screen.ripple(crate::ui::RESTART_KEY),
                key: crate::ui::RESTART_KEY,
                width,
                height: RESTART_ROW_HEIGHT,
            }
            .view(theme),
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

fn hint_text(view: &SystemView, intl: &Intl) -> String {
    match (view.hint, view.declined_reason.as_deref()) {
        (RestartHint::Rest, _) => format_message!(
            intl,
            default_message: "Hold {seconds} s to restart the Deck",
            description: "Settings › System, under Restart at rest; seconds is how long to hold, such as 5",
            values: { seconds: crate::fsm::RESTART_HOLD.as_secs() },
        ),
        (RestartHint::Holding { seconds_left }, _) => format_message!(
            intl,
            default_message: "Restarting in {seconds} s · release to cancel",
            description: "Settings › System, under Restart while it is held; seconds counts down to 1",
            values: { seconds: seconds_left },
        ),
        (RestartHint::Restarting, _) => format_message!(
            intl,
            default_message: "Restarting…",
            description: "Settings › System, under Restart once the hold completed, while the Deck goes down",
        ),
        (RestartHint::Declined, Some(reason)) => format_message!(
            intl,
            default_message: "Can't restart now: {reason}",
            description: "Settings › System, under Restart for a few seconds after the Deck refused to restart; reason is the Deck's own sentence, such as An upgrade is in progress",
            values: { reason: reason },
        ),
        (RestartHint::Declined | RestartHint::Failed, _) => format_message!(
            intl,
            default_message: "Couldn't restart. Try again.",
            description: "Settings › System, under Restart for a few seconds after the Deck did not restart",
        ),
        (RestartHint::Unavailable, _) => format_message!(
            intl,
            default_message: "Not available on this Deck",
            description: "Settings › System, under Restart on a Deck whose system cannot restart it from here",
        ),
    }
}
