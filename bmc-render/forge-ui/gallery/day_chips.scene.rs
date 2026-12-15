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

//! The day chips: weekdays, none lit, a week starting on Sunday, Czech, and pressed.

use std::time::Duration;

use bmc_forge_ui::day_chips::{DIAMETER, DayChip};
use bmc_forge_ui::motion::{Ripple, RippleSample};
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{DayChips, Theme, Toggle, TypeRole};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Day Chips" }

const MONDAY_FIRST: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const SUNDAY_FIRST: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
const CZECH: [&str; 7] = ["Po", "Út", "St", "Čt", "Pá", "So", "Ne"];

fn chips(
    labels: [&'static str; 7],
    lit: [bool; 7],
    ripple: Option<RippleSample>,
) -> DayChips<'static> {
    DayChips {
        days: std::array::from_fn(|i| DayChip {
            label: labels[i],
            state: Toggle::from(lit[i]),
            key: labels[i],
            ripple: if i == 5 { ripple } else { None },
        }),
    }
}

#[scene(default)]
fn day_chips(ctx: &mut SceneCtx, ui: &mut Ui) {
    let pressed_ms = ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get();
    let ripple = Ripple::from_hit(
        TouchHit {
            x: DIAMETER * 0.7,
            y: DIAMETER * 0.3,
            width: DIAMETER,
            height: DIAMETER,
        },
        Duration::ZERO,
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the slider steps through whole, positive milliseconds"
    )]
    let ripple = ripple.sample(Duration::from_millis(pressed_ms as u64));
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let weekdays = [true, true, true, true, true, false, false];
        let states = [
            ("weekdays", chips(MONDAY_FIRST, weekdays, None)),
            ("none lit", chips(MONDAY_FIRST, [false; 7], None)),
            (
                "Sunday first",
                chips(SUNDAY_FIRST, [false, true, true, true, true, true, false], None),
            ),
            ("Czech", chips(CZECH, weekdays, None)),
            ("pressed", chips(MONDAY_FIRST, weekdays, ripple)),
        ];
        col(
            props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            states.map(|(name, chips)| {
                row(
                    props!(gap: GAP_SMALL, cross_align: CrossAlign::Center),
                    [
                        col(
                            props!(width: 160.0),
                            [text(name, TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant))],
                        ),
                        chips.view(&theme),
                    ],
                )
            }),
        )
    });
}
