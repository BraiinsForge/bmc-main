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

//! The toggle tile in every state it has.

use std::time::Duration;

use bmc_forge_ui::icons::{self, IconPair};
use bmc_forge_ui::motion::{
    Hold, HoldLength, HoldSample, Ripple, RippleSample, Shake, ShakeSample,
};
use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::toggle_tile::{HEIGHT, Status, TileFeedback};
use bmc_forge_ui::{Availability, Theme, Toggle, ToggleTile};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Toggle Tile" }

const WIDTH: f32 = 400.0;
const COLUMNS: usize = 3;
const HOLD: HoldLength =
    HoldLength::from_ring(Duration::from_secs(2)).expect("BUG: a ring takes time");

/// The scene's motion values, each sampled at the time its knob sets.
#[derive(Clone, Copy)]
struct Motion {
    ripple: Option<RippleSample>,
    shake: ShakeSample,
    /// `None` once the hold's motion has settled, as a caller stops passing it.
    hold: Option<HoldSample>,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the sliders step through whole, positive milliseconds"
)]
fn ms(slider: f32) -> Duration {
    Duration::from_millis(slider as u64)
}

/// The scene's motion values and the hold's countdown, each sampled at the time its knob sets.
fn motion(ctx: &mut SceneCtx) -> (Motion, String) {
    let pressed = ms(ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get());
    let shaken = ms(ctx
        .slider("Shaken for (ms)", 60.0, 0.0, 1_000.0, 10.0)
        .get());
    let held = ms(ctx
        .slider("Held for (ms)", 1_000.0, 0.0, 2_600.0, 10.0)
        .get());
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
    let mut hold = Hold::new(HOLD, Duration::ZERO);
    // A completed hold would be the control's action; the scene only shows the ring.
    let _ = hold.poll(held);
    let countdown = hold.left(held).map_or_else(
        || "Restarting…".to_owned(),
        |left| format!("Restart in {:.1} s", left.as_secs_f64()),
    );
    let motion = Motion {
        ripple: ripple.sample(pressed),
        shake: Shake::new(Duration::ZERO).sample(shaken),
        hold: hold.moving(held).then(|| hold.sample(held)),
    };
    (motion, countdown)
}

fn icon_pairs() -> (IconPair, IconPair) {
    let led = IconPair {
        on: ensure_registered(&icons::LIGHTBULB),
        off: ensure_registered(&icons::LIGHTBULB_OUTLINE),
    };
    (led, IconPair::from_icon(ensure_registered(&icons::RESTART)))
}

fn grid(theme: &Theme, tiles: &[ToggleTile<'_>]) -> Node {
    col(
        props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
        tiles
            .chunks(COLUMNS)
            .map(|line| {
                row(
                    props!(gap: BLOCK_GAP),
                    line.iter().map(|tile| tile.view(theme)),
                )
            })
            .collect::<Vec<_>>(),
    )
}

#[scene(default)]
fn toggle_tile(ctx: &mut SceneCtx, ui: &mut Ui) {
    let (motion, countdown) = motion(ctx);
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let (led, restart) = icon_pairs();
        grid(&theme, &tiles(led, restart, motion, &countdown))
    });
}

/// The states an on tile shows differently: dimmed, pressed,
/// its hold's hint dimmed into the accent, and its hold ring in the colour on the accent.
#[scene]
fn toggle_tile_on(ctx: &mut SceneCtx, ui: &mut Ui) {
    let (motion, countdown) = motion(ctx);
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let (led, restart) = icon_pairs();
        grid(&theme, &on_tiles(led, restart, motion, &countdown))
    });
}

fn on_tiles(
    led: IconPair,
    restart: IconPair,
    motion: Motion,
    countdown: &str,
) -> [ToggleTile<'_>; 4] {
    let on = ToggleTile {
        icons: led,
        title: "LED",
        state: Toggle::On,
        status: Status::Plain("On"),
        detail: None,
        availability: Availability::Enabled,
        feedback: TileFeedback::default(),
        key: "",
        width: WIDTH,
    };
    [
        ToggleTile {
            key: "on, disabled",
            status: Status::Plain("Needs Wi-Fi"),
            availability: Availability::Disabled,
            ..on
        },
        ToggleTile {
            key: "on, pressed",
            feedback: TileFeedback {
                ripple: motion.ripple,
                ..TileFeedback::default()
            },
            ..on
        },
        ToggleTile {
            key: "on, hold at rest",
            icons: restart,
            title: "Restart",
            status: Status::Hint("Hold 2 s to restart"),
            ..on
        },
        ToggleTile {
            key: "on, holding",
            icons: restart,
            title: "Restart",
            status: Status::Plain(countdown),
            feedback: TileFeedback {
                hold: motion.hold,
                ..TileFeedback::default()
            },
            ..on
        },
    ]
}

fn tiles(led: IconPair, restart: IconPair, motion: Motion, countdown: &str) -> [ToggleTile<'_>; 9] {
    let at_rest = TileFeedback::default();
    let base = ToggleTile {
        icons: led,
        title: "LED",
        state: Toggle::Off,
        status: Status::Plain("Off"),
        detail: None,
        availability: Availability::Enabled,
        feedback: at_rest,
        key: "",
        width: WIDTH,
    };
    let hold_tile = ToggleTile {
        icons: restart,
        title: "Restart",
        ..base
    };
    [
        ToggleTile { key: "off", ..base },
        ToggleTile {
            key: "on",
            state: Toggle::On,
            status: Status::Plain("On"),
            detail: Some("Rainbow"),
            ..base
        },
        ToggleTile {
            key: "pressed",
            feedback: TileFeedback {
                ripple: motion.ripple,
                ..at_rest
            },
            ..base
        },
        ToggleTile {
            key: "pending",
            state: Toggle::On,
            status: Status::Plain("Turning on…"),
            ..base
        },
        ToggleTile {
            key: "disabled",
            status: Status::Plain("Needs Wi-Fi"),
            availability: Availability::Disabled,
            ..base
        },
        ToggleTile {
            key: "disabled, pressed",
            status: Status::Plain("Needs Wi-Fi"),
            availability: Availability::Disabled,
            feedback: TileFeedback {
                shake: Some(motion.shake),
                ..at_rest
            },
            ..base
        },
        ToggleTile {
            key: "hold at rest",
            status: Status::Hint("Hold 2 s to restart"),
            ..hold_tile
        },
        ToggleTile {
            key: "holding",
            status: Status::Plain(countdown),
            feedback: TileFeedback {
                hold: motion.hold,
                ..at_rest
            },
            ..hold_tile
        },
        ToggleTile {
            key: "long title",
            title: "Do not disturb while the Deck charges overnight",
            state: Toggle::On,
            status: Status::Plain("On"),
            detail: Some("until 7:00"),
            ..base
        },
    ]
}
