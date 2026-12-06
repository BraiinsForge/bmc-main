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

//! The header bar of a sub-page with an action, of a top page, and in German.

use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, HeaderBar, IconButton, PillButton, Theme, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Header Bar" }

/// The Deck's width inside its screen margins.
const WIDTH: f32 = 1_232.0;

#[scene(default)]
fn header_bar(ctx: &mut SceneCtx, ui: &mut Ui) {
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let button = |icon, key| IconButton {
            icon: ensure_registered(icon),
            availability: Availability::Enabled,
            ripple: None,
            key,
        };
        let action = |label, key| PillButton {
            icon: ensure_registered(&icons::PLUS),
            label,
            availability: Availability::Enabled,
            ripple: None,
            key,
        };
        let sub_page = HeaderBar {
            back: Some(button(&icons::ARROW_LEFT, "back")),
            title: "Alarms",
            action: Some(action("Add alarm", "add")),
            close: button(&icons::CLOSE, "close"),
            width: WIDTH,
        };
        let top_page = HeaderBar {
            back: None,
            title: "Settings",
            action: None,
            close: button(&icons::CLOSE, "close-top"),
            width: WIDTH,
        };
        let german = HeaderBar {
            back: Some(button(&icons::ARROW_LEFT, "back-de")),
            title: "Wecker",
            action: Some(action("Wecker hinzufügen", "add-de")),
            close: button(&icons::CLOSE, "close-de"),
            width: WIDTH,
        };
        let long_title = HeaderBar {
            back: Some(button(&icons::ARROW_LEFT, "back-long")),
            title: "Benachrichtigungen, Töne, Ruhezeiten über Nacht und am Wochenende für jeden Wecker",
            action: Some(action("Hinzufügen", "add-long")),
            close: button(&icons::CLOSE, "close-long"),
            width: WIDTH,
        };
        col(
            props!(padding: SCREEN_MARGIN, gap: 2.0 * BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                sub_page.view(&theme),
                top_page.view(&theme),
                german.view(&theme),
                long_title.view(&theme),
            ],
        )
    });
}
