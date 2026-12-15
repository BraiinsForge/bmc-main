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

//! The nav tile at rest and pressed, beside a toggle tile it shares a grid with.

use std::time::Duration;

use bmc_forge_ui::icons::{self, IconPair};
use bmc_forge_ui::motion::Ripple;
use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::toggle_tile::{HEIGHT, Status, TileFeedback};
use bmc_forge_ui::{Availability, NavTile, Theme, Toggle, ToggleTile};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Nav Tile" }

const WIDTH: f32 = 400.0;

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the slider steps through whole, positive milliseconds"
)]
fn ms(slider: f32) -> u32 {
    slider as u32
}

#[scene(default)]
fn nav_tile(ctx: &mut SceneCtx, ui: &mut Ui) {
    let pressed_ms = ms(ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get());
    let theme = Theme::default();
    // Pressed near a corner, so the shot shows the ripple cut at the rounding.
    let ripple = Ripple::from_hit(
        TouchHit {
            x: WIDTH * 0.85,
            y: HEIGHT * 0.2,
            width: WIDTH,
            height: HEIGHT,
        },
        Duration::ZERO,
    );
    let ripple = ripple.sample(Duration::from_millis(u64::from(pressed_ms)));
    ctx.node_stage(ui, Full, move || {
        let chevron = ensure_registered(&icons::CHEVRON_RIGHT);
        let restart = ensure_registered(&icons::RESTART);
        let nav = NavTile {
            icon: restart,
            chevron,
            title: "Alarms",
            supporting: Some("2 set · next at 06:30"),
            ripple: None,
            key: "alarms",
            width: WIDTH,
        };
        let toggle = ToggleTile {
            icons: IconPair {
                on: ensure_registered(&icons::LIGHTBULB),
                off: ensure_registered(&icons::LIGHTBULB_OUTLINE),
            },
            title: "LED",
            state: Toggle::Off,
            status: Status::Plain("Off"),
            detail: None,
            availability: Availability::Enabled,
            feedback: TileFeedback::default(),
            key: "led",
            width: WIDTH,
        };
        col(
            props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                row(
                    props!(gap: BLOCK_GAP),
                    [
                        nav.view(&theme),
                        NavTile {
                            ripple,
                            key: "pressed",
                            ..nav
                        }
                        .view(&theme),
                        toggle.view(&theme),
                    ],
                ),
                row(
                    props!(gap: BLOCK_GAP),
                    [NavTile {
                        supporting: Some("A supporting line long enough to run out of room"),
                        key: "long",
                        ..nav
                    }
                    .view(&theme)],
                ),
            ],
        )
    });
}
