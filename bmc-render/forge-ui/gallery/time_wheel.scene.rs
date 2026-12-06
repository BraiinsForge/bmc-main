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

//! The time wheel on the page, at the time, roll and pressed arrow the knobs set.

use bmc_forge_ui::spacing::SCREEN_MARGIN;
use bmc_forge_ui::time_wheel::{
    Arrow, ArrowIcons, Clock, Periods, ROW_PITCH, Roll, Step, StepField,
};
use bmc_forge_ui::{Theme, TimeWheel, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Time Wheel" }

const CLOCKS: [&str; 2] = ["24 h", "12 h"];
const PRESSED: [&str; 5] = ["none", "hour up", "hour down", "minute up", "minute down"];
const WHEELS: [&str; 2] = ["minute", "hour"];

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the sliders step through whole, positive numbers"
)]
fn whole(slider: f32) -> u32 {
    slider as u32
}

#[scene(default)]
fn time_wheel(ctx: &mut SceneCtx, ui: &mut Ui) {
    let clock = if ctx.select("Clock", &CLOCKS, 0).get() == 0 {
        Clock::H24
    } else {
        Clock::H12(Periods { am: "AM", pm: "PM" })
    };
    let hour = whole(ctx.slider("Hour", 6.0, 0.0, 23.0, 1.0).get());
    let minute = whole(ctx.slider("Minute", 30.0, 0.0, 59.0, 1.0).get());
    let rolled_field = if ctx.select("Rolled", &WHEELS, 0).get() == 0 {
        StepField::Minute
    } else {
        StepField::Hour
    };
    let rolled = ctx
        .slider("Rolled up (px)", 0.0, -ROW_PITCH, ROW_PITCH, 1.0)
        .get();
    let arrow = |field, step| Some(Arrow { field, step });
    let pressed = match ctx.select("Pressed", &PRESSED, 0).get() {
        1 => arrow(StepField::Hour, Step::Up),
        2 => arrow(StepField::Hour, Step::Down),
        3 => arrow(StepField::Minute, Step::Up),
        4 => arrow(StepField::Minute, Step::Down),
        _ => None,
    };
    let roll = (rolled != 0.0).then_some(Roll {
        field: rolled_field,
        offset: rolled,
    });
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || {
        let wheel = TimeWheel {
            hour,
            minute,
            clock,
            key: "wheel",
            icons: ArrowIcons {
                up: ensure_registered(&icons::CHEVRON_UP),
                down: ensure_registered(&icons::CHEVRON_DOWN),
            },
            pressed,
            roll,
        };
        row(
            props!(
                padding: SCREEN_MARGIN,
                background: theme.scheme.surface,
                cross_align: CrossAlign::Center,
                justify_content: Justify::Center,
                flex: 1,
            ),
            [wheel.view(&theme)],
        )
    });
}
