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

//! Every colour role of the theme and every step of the type scale, on the Deck's screen.

use bmc_forge_ui::shape::RADIUS_SMALL;
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{AccentPreset, Appearance, Theme, TypeRole};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Theme" }

const SWATCH: f32 = 44.0;
const SWATCH_CELL_WIDTH: f32 = 300.0;
const SWATCHES_PER_ROW: usize = 2;
const TYPE_LABEL_WIDTH: f32 = 200.0;
const TYPE_SAMPLE: &str = "Alarm 06:30";

fn roles(theme: &Theme) -> [(&'static str, Color); 14] {
    let s = &theme.scheme;
    let a = &theme.accent;
    [
        ("surface", s.surface),
        ("surface_container_low", s.surface_container_low),
        ("surface_container", s.surface_container),
        ("surface_container_highest", s.surface_container_highest),
        ("outline_variant", s.outline_variant),
        ("outline", s.outline),
        ("primary_container", a.primary_container),
        ("on_primary_container", a.on_primary_container),
        ("primary", a.primary),
        ("selection tint", a.selection_tint(s)),
        ("on_surface", s.on_surface),
        ("on_surface_variant", s.on_surface_variant),
        ("alarm", s.alarm),
        ("scrim", s.scrim),
    ]
}

/// RRGGBB, with an AA byte after it for a translucent role such as the scrim.
fn hex(color: Color) -> String {
    let rgba = color.to_u32();
    if color.alpha() == u8::MAX {
        format!("#{:06X}", rgba >> 8)
    } else {
        format!("#{rgba:08X}")
    }
}

fn swatch(theme: &Theme, name: &str, color: Color) -> Node {
    let s = &theme.scheme;
    row(
        props!(width: SWATCH_CELL_WIDTH, gap: GAP_SMALL, cross_align: CrossAlign::Center),
        [
            col(
                props!(
                    width: SWATCH,
                    height: SWATCH,
                    background: color,
                    border_radius: RADIUS_SMALL,
                    border_width: 1,
                    border_color: s.outline_variant,
                ),
                [],
            ),
            col(
                props!(),
                [
                    text(name, TypeRole::CAPTION_SMALL.style(s.on_surface)),
                    text(
                        hex(color),
                        TypeRole::CAPTION_SMALL.style(s.on_surface_variant),
                    ),
                ],
            ),
        ],
    )
}

fn palette(theme: &Theme) -> Node {
    // Half the small gap between rows, so every role fits the Deck's height.
    col(
        props!(gap: GAP_SMALL / 2.0),
        roles(theme).chunks(SWATCHES_PER_ROW).map(|line| {
            row(
                props!(gap: BLOCK_GAP),
                line.iter().map(|&(name, color)| swatch(theme, name, color)),
            )
        }),
    )
}

fn type_scale(theme: &Theme) -> Node {
    let s = &theme.scheme;
    col(
        props!(gap: GAP_SMALL),
        TypeRole::ALL.map(|(name, role)| {
            row(
                props!(gap: BLOCK_GAP, cross_align: CrossAlign::Center),
                [
                    col(
                        props!(width: TYPE_LABEL_WIDTH),
                        [text(
                            format!("{name} {}/{}", role.size, role.weight.0),
                            TypeRole::CAPTION_SMALL.style(s.on_surface_variant),
                        )],
                    ),
                    text(typography::unbroken(TYPE_SAMPLE), role.style(s.on_surface)),
                ],
            )
        }),
    )
}

#[scene(default)]
fn theme(ctx: &mut SceneCtx, ui: &mut Ui) {
    let ids: Vec<&str> = AccentPreset::ALL.iter().map(|preset| preset.id).collect();
    let theme = Theme::from_preset(
        &AccentPreset::ALL[ctx.select("Accent", &ids, 0).get()],
        Appearance::Dark,
    );
    ctx.node_stage(ui, Full, move || {
        row(
            props!(
                padding: SCREEN_MARGIN,
                gap: 2.0 * SCREEN_MARGIN,
                background: theme.scheme.surface,
                flex: 1,
            ),
            [palette(&theme), type_scale(&theme)],
        )
    });
}
