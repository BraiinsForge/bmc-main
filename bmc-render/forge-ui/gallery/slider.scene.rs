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

//! The slider in every state it has, from empty to full.

use bmc_forge_ui::slider::Grip;
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, Slider, Theme, TypeRole, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Slider" }

/// A slider as wide as one of a page's two columns.
const WIDTH: f32 = 356.0;

#[scene(default)]
fn slider(ctx: &mut SceneCtx, ui: &mut Ui) {
    let value = ctx.slider("Value", 0.4, 0.0, 1.0, 0.01).get();
    let theme = Theme::default();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the knob runs from 0 to 1"
    )]
    let percent = (value * 100.0).round() as u16;
    ctx.node_stage(ui, Full, move || {
        let volume = ensure_registered(&icons::VOLUME);
        let brightness = ensure_registered(&icons::BRIGHTNESS);
        let states = [
            (
                "idle",
                volume,
                value,
                Some(percent),
                Grip::Idle,
                Availability::Enabled,
            ),
            (
                "dragging",
                volume,
                value,
                Some(percent),
                Grip::Dragging,
                Availability::Enabled,
            ),
            (
                "disabled",
                volume,
                value,
                Some(percent),
                Grip::Idle,
                Availability::Disabled,
            ),
            (
                "nearly empty",
                brightness,
                0.03,
                Some(3),
                Grip::Idle,
                Availability::Enabled,
            ),
            (
                "past the number",
                brightness,
                0.92,
                Some(92),
                Grip::Idle,
                Availability::Enabled,
            ),
            (
                "full",
                brightness,
                1.0,
                Some(100),
                Grip::Idle,
                Availability::Enabled,
            ),
            (
                "no number",
                brightness,
                0.6,
                None,
                Grip::Idle,
                Availability::Enabled,
            ),
        ];
        row(
            props!(
                padding: SCREEN_MARGIN,
                gap: BLOCK_GAP,
                background: theme.scheme.surface,
                flex: 1,
                wrap: true,
            ),
            states.map(|(name, icon, value, readout, grip, availability)| {
                col(
                    props!(gap: GAP_SMALL),
                    [
                        text(
                            name,
                            TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
                        ),
                        Slider {
                            icon,
                            value,
                            readout,
                            grip,
                            availability,
                            key: name,
                            width: WIDTH,
                        }
                        .view(&theme),
                    ],
                )
            }),
        )
    });
}
