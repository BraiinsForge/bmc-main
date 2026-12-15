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

//! The hold row in every state it has.

use std::time::Duration;

use bmc_forge_ui::hold_row::HEIGHT;
use bmc_forge_ui::icons;
use bmc_forge_ui::motion::{
    Hold, HoldLength, HoldSample, Ripple, RippleSample, Shake, ShakeSample,
};
use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::toggle_tile::{Status, TileFeedback};
use bmc_forge_ui::{Availability, HoldRow, Theme};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Hold Row" }

const WIDTH: f32 = 560.0;
const COLUMNS: usize = 2;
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
    // Pressed near the right end, so the shot shows the ripple cut at the rounding.
    let ripple = Ripple::from_hit(
        TouchHit {
            x: WIDTH * 0.9,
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
        |left| {
            format!(
                "Restarting in {:.0} s · release to cancel",
                left.as_secs_f64().ceil()
            )
        },
    );
    let motion = Motion {
        ripple: ripple.sample(pressed),
        shake: Shake::new(Duration::ZERO).sample(shaken),
        hold: hold.moving(held).then(|| hold.sample(held)),
    };
    (motion, countdown)
}

#[scene(default)]
fn hold_row(ctx: &mut SceneCtx, ui: &mut Ui) {
    let (motion, countdown) = motion(ctx);
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let icon = ensure_registered(&icons::RESTART);
        let rows = rows(icon, motion, &countdown);
        col(
            props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            rows.chunks(COLUMNS)
                .map(|line| {
                    row(
                        props!(gap: BLOCK_GAP),
                        line.iter().map(|hold_row| hold_row.view(&theme)),
                    )
                })
                .collect::<Vec<_>>(),
        )
    });
}

fn rows(icon: Option<SvgId>, motion: Motion, countdown: &str) -> [HoldRow<'_>; 8] {
    let at_rest = TileFeedback::default();
    let base = HoldRow {
        icon,
        title: "Restart",
        status: Status::Hint("Hold 2 s to restart the Deck"),
        availability: Availability::Enabled,
        feedback: at_rest,
        key: "",
        width: WIDTH,
    };
    let unavailable = HoldRow {
        status: Status::Hint("Not available on this Deck"),
        availability: Availability::Disabled,
        ..base
    };
    [
        HoldRow {
            key: "at rest",
            ..base
        },
        HoldRow {
            key: "pressed",
            feedback: TileFeedback {
                ripple: motion.ripple,
                ..at_rest
            },
            ..base
        },
        HoldRow {
            key: "holding",
            status: Status::Plain(countdown),
            feedback: TileFeedback {
                hold: motion.hold,
                ..at_rest
            },
            ..base
        },
        HoldRow {
            key: "let go early",
            feedback: TileFeedback {
                shake: Some(motion.shake),
                ..at_rest
            },
            ..base
        },
        HoldRow {
            key: "failed",
            status: Status::Plain("Couldn't restart. Try again."),
            ..base
        },
        HoldRow {
            key: "long title",
            title: "Restart the Deck and every widget running on it",
            ..base
        },
        HoldRow {
            key: "disabled",
            ..unavailable
        },
        HoldRow {
            key: "disabled, pressed",
            feedback: TileFeedback {
                shake: Some(motion.shake),
                ..at_rest
            },
            ..unavailable
        },
    ]
}
