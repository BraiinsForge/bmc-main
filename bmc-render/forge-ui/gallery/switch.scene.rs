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

//! The switch in every state it has.

use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, Switch, Theme, Toggle, TypeRole};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Switch" }

const STATES: [(&str, Toggle, Availability); 4] = [
    ("off", Toggle::Off, Availability::Enabled),
    ("on", Toggle::On, Availability::Enabled),
    ("disabled off", Toggle::Off, Availability::Disabled),
    ("disabled on", Toggle::On, Availability::Disabled),
];

#[scene(default)]
fn switch(ctx: &mut SceneCtx, ui: &mut Ui) {
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        row(
            props!(
                padding: SCREEN_MARGIN,
                gap: 3.0 * BLOCK_GAP,
                background: theme.scheme.surface,
                flex: 1,
            ),
            STATES.map(|(label, state, availability)| {
                col(
                    props!(gap: GAP_SMALL),
                    [
                        text(
                            label,
                            TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
                        ),
                        Switch {
                            state,
                            availability,
                            key: label,
                        }
                        .view(&theme),
                    ],
                )
            }),
        )
    });
}
