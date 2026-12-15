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

//! The round icon button in every state it has.

use std::time::Duration;

use bmc_forge_ui::icon_button::SIZE;
use bmc_forge_ui::motion::Ripple;
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, IconButton, Theme, TypeRole, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Icon Button" }

#[scene(default)]
fn icon_button(ctx: &mut SceneCtx, ui: &mut Ui) {
    let pressed_ms = ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get();
    let theme = Theme::default();
    // Pressed off-centre, as a thumb lands.
    let ripple = Ripple::from_hit(
        TouchHit {
            x: SIZE * 0.7,
            y: SIZE * 0.65,
            width: SIZE,
            height: SIZE,
        },
        Duration::ZERO,
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the slider steps through whole, positive milliseconds"
    )]
    let ripple = ripple.sample(Duration::from_millis(pressed_ms as u64));
    ctx.node_stage(ui, Full, move || {
        let back = ensure_registered(&icons::ARROW_LEFT);
        let close = ensure_registered(&icons::CLOSE);
        let states = [
            ("back", back, Availability::Enabled, None),
            ("close", close, Availability::Enabled, None),
            ("pressed", close, Availability::Enabled, ripple),
            ("disabled", back, Availability::Disabled, None),
        ];
        row(
            props!(
                padding: SCREEN_MARGIN,
                gap: 3.0 * BLOCK_GAP,
                background: theme.scheme.surface,
                flex: 1,
            ),
            states.map(|(label, icon, availability, ripple)| {
                col(
                    props!(gap: GAP_SMALL),
                    [
                        text(
                            label,
                            TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
                        ),
                        IconButton {
                            icon,
                            availability,
                            ripple,
                            key: label,
                        }
                        .view(&theme),
                    ],
                )
            }),
        )
    });
}
