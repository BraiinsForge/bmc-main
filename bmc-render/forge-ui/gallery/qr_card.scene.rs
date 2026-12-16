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

//! The QR card for the device's page and for a long setup-network payload, at two sizes,
//! and the card around a code the host encodes.

use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{HostQrCard, QrCard, Theme, TypeRole};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / QR Card" }

const URL: &str = "http://192.168.1.20";
const SETUP: &str =
    "WIFI:T:WPA;S:Braiins Deck setup network;P:a long passphrase for the setup;H:false;;";

#[scene(default)]
fn qr_card(ctx: &mut SceneCtx, ui: &mut Ui) {
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let card = |label, payload, size| {
            col(
                props!(gap: GAP_SMALL),
                [
                    text(
                        label,
                        TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
                    ),
                    QrCard { payload, size }.view(&theme),
                ],
            )
        };
        row(
            props!(padding: SCREEN_MARGIN, gap: 2.0 * BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                card("device page, 240", Some(URL), 240.0),
                card("setup network, 240", Some(SETUP), 240.0),
                card("device page, 320", Some(URL), 320.0),
                card("no address yet, 240", None, 240.0),
            ],
        )
    });
}

#[scene("Host QR Card")]
fn host_qr_card(ctx: &mut SceneCtx, ui: &mut Ui) {
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let card = |label, size| {
            col(
                props!(gap: GAP_SMALL),
                [
                    text(
                        label,
                        TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
                    ),
                    HostQrCard { payload: URL, size }.view(&theme),
                ],
            )
        };
        row(
            props!(padding: SCREEN_MARGIN, gap: 2.0 * BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                card("device page, 232", 232.0),
                card("device page, 190", 190.0),
                card("device page, 176", 176.0),
            ],
        )
    });
}
