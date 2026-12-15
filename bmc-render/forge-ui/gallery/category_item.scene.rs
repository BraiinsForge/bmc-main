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

//! A category column: one item selected, one pressed, and German titles to fit.

use std::time::Duration;

use bmc_forge_ui::category_item::{HEIGHT, Selection, WIDTH};
use bmc_forge_ui::motion::Ripple;
use bmc_forge_ui::spacing::{BLOCK_GAP, ROW_GAP, SCREEN_MARGIN};
use bmc_forge_ui::{CategoryItem, Theme, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Category Item" }

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the slider steps through whole, positive milliseconds"
)]
fn ms(slider: f32) -> u32 {
    slider as u32
}

#[scene(default)]
fn category_item(ctx: &mut SceneCtx, ui: &mut Ui) {
    let pressed_ms = ms(ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get());
    let theme = Theme::default();
    let ripple = Ripple::from_hit(
        TouchHit {
            x: WIDTH * 0.8,
            y: HEIGHT * 0.3,
            width: WIDTH,
            height: HEIGHT,
        },
        Duration::ZERO,
    );
    let ripple = ripple.sample(Duration::from_millis(u64::from(pressed_ms)));
    ctx.node_stage(ui, Full, move || {
        let item = |icon, title, supporting, selection, key| CategoryItem {
            icon: ensure_registered(icon),
            title,
            supporting: Some(supporting),
            selection,
            ripple: None,
            key,
        };
        let english = [
            item(&icons::ALARM, "Alarms", "2 set · next at 06:30", Selection::Selected, "alarms"),
            item(&icons::BRIGHTNESS, "Display", "Brightness 70 %", Selection::Unselected, "display"),
            CategoryItem {
                ripple,
                ..item(&icons::VOLUME, "Sound", "Volume 40 %", Selection::Unselected, "sound")
            },
            item(&icons::LIGHTBULB_OUTLINE, "LED", "Rainbow", Selection::Unselected, "led"),
            item(&icons::WIFI, "Network", "Home", Selection::Unselected, "network"),
            item(&icons::COG, "System", "Version 26.12", Selection::Unselected, "system"),
        ];
        let german = [
            item(&icons::RESTART, "Benachrichtigungen", "Keine", Selection::Selected, "de-1"),
            item(&icons::COG, "Datum und Uhrzeit", "Automatisch", Selection::Unselected, "de-2"),
        ];
        row(
            props!(padding: SCREEN_MARGIN, gap: 3.0 * BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                col(props!(gap: ROW_GAP), english.map(|it| it.view(&theme))),
                col(props!(gap: ROW_GAP), german.map(|it| it.view(&theme))),
            ],
        )
    });
}
