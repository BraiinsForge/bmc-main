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

//! The body under a fixed-size control, at rest, rippling and holding, off and on.

use std::time::Duration;

use bmc_forge_ui::motion::Ripple;
use bmc_forge_ui::shape::RADIUS_LARGE;
use bmc_forge_ui::shape::Radii;
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::tile_body::{HoldRing, TileBody};
use bmc_forge_ui::{Theme, TypeRole};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Tile Body" }

const WIDTH: f32 = 400.0;
const HEIGHT: f32 = 104.0;
const ICON_SIZE: f32 = 32.0;
const ICON_CENTRE: (f32, f32) = (66.0, HEIGHT / 2.0);

fn tile(theme: &Theme, label: &str, on: bool, body: TileBody) -> Node {
    let fill = if on {
        theme.accent.primary_container
    } else {
        theme.scheme.surface_container_highest
    };
    col(
        props!(gap: GAP_SMALL),
        [
            text(
                label,
                TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
            ),
            canvas(
                props!(width: WIDTH, height: HEIGHT),
                TileBody {
                    fill: Some(fill),
                    ..body
                }
                .draws(theme),
            ),
        ],
    )
}

#[scene(default)]
fn tile_body(ctx: &mut SceneCtx, ui: &mut Ui) {
    let on = ctx.toggle("On", false).get();
    let pressed_ms = ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get();
    let progress = ctx.slider("Ring progress", 0.6, 0.0, 1.0, 0.01).get();
    let theme = Theme::default();
    let rest = TileBody {
        width: WIDTH,
        height: HEIGHT,
        radii: Radii::new(RADIUS_LARGE),
        fill: None,
        ripple: None,
        ring: None,
    };
    // Pressed near a corner, so the shot shows the ripple cut at the rounding.
    let ripple = Ripple::from_hit(
        TouchHit {
            x: WIDTH * 0.92,
            y: HEIGHT * 0.15,
            width: WIDTH,
            height: HEIGHT,
        },
        Duration::ZERO,
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the slider steps through whole, positive milliseconds"
    )]
    let ripple = ripple.sample(Duration::from_millis(pressed_ms as u64));
    let ring = HoldRing {
        icon_centre: ICON_CENTRE,
        icon_size: ICON_SIZE,
        progress,
        color: if on {
            theme.accent.on_primary_container
        } else {
            theme.scheme.on_surface
        },
    };
    ctx.node_stage(ui, Full, move || {
        col(
            props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                row(
                    props!(gap: BLOCK_GAP),
                    [
                        tile(&theme, "rest", on, rest),
                        tile(
                            &theme,
                            "ripple",
                            on,
                            TileBody {
                                ripple,
                                ..rest
                            },
                        ),
                    ],
                ),
                row(
                    props!(gap: BLOCK_GAP),
                    [
                        tile(
                            &theme,
                            "ring",
                            on,
                            TileBody {
                                ring: Some(ring),
                                ..rest
                            },
                        ),
                        tile(
                            &theme,
                            "ripple + ring",
                            on,
                            TileBody {
                                ripple,
                                ring: Some(ring),
                                ..rest
                            },
                        ),
                    ],
                ),
            ],
        )
    });
}
