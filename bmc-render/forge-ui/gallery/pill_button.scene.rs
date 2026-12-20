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

//! The pill button in every state and emphasis it has, and at the widths its labels give it.

use std::time::Duration;

use bmc_forge_ui::motion::{Ripple, RippleSample};
use bmc_forge_ui::pill_button::{Emphasis, HEIGHT};
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, PillButton, Theme, TypeRole, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Pill Button" }

/// About as wide as the host lays out "Settings" with its icon;
/// a widget gets the real width with the touch.
const SETTINGS_WIDTH: f32 = 160.0;

fn tonal(key: &'static str, icon: Option<SvgId>, label: &'static str) -> PillButton<'static> {
    PillButton {
        icon,
        ..PillButton::new(label, key)
    }
}

fn filled(key: &'static str, label: &'static str) -> PillButton<'static> {
    PillButton {
        emphasis: Emphasis::Filled,
        ..PillButton::new(label, key)
    }
}

fn states(ripple: Option<RippleSample>, progress: f32) -> [PillButton<'static>; 13] {
    let cog = ensure_registered(&icons::COG);
    let plus = ensure_registered(&icons::PLUS);
    [
        tonal("settings", cog, "Settings"),
        tonal("add alarm", plus, "Add alarm"),
        tonal("label only", None, "Done"),
        PillButton {
            ripple,
            ..tonal("pressed", cog, "Settings")
        },
        PillButton {
            availability: Availability::Disabled,
            ..tonal("disabled", plus, "Add alarm")
        },
        tonal("long label", cog, "Einstellungen"),
        filled("filled", "Save"),
        PillButton {
            ripple,
            ..filled("filled pressed", "Delete")
        },
        PillButton {
            pending: Some("Deleting…"),
            ..filled("filled pending", "Delete")
        },
        PillButton {
            availability: Availability::Disabled,
            ..filled("filled disabled", "Save")
        },
        PillButton {
            progress: Some(progress),
            ..tonal("progress", None, "Cancel")
        },
        PillButton {
            progress: Some(progress),
            ..filled("filled progress", "Cancel")
        },
        PillButton {
            progress: Some(progress),
            ripple,
            ..tonal("progress pressed", None, "Cancel")
        },
    ]
}

fn on_a_panel(ripple: Option<RippleSample>, progress: f32) -> [PillButton<'static>; 2] {
    [
        PillButton {
            progress: Some(progress),
            ..tonal("progress on a panel", None, "Cancel")
        },
        PillButton {
            progress: Some(progress),
            ripple,
            ..tonal("progress pressed on a panel", None, "Cancel")
        },
    ]
}

fn captioned(theme: &Theme, button: PillButton<'_>, backdrop: Color) -> Node {
    col(
        props!(gap: GAP_SMALL, cross_align: CrossAlign::Start),
        [
            text(
                button.key,
                TypeRole::CAPTION_SMALL.style(theme.scheme.on_surface_variant),
            ),
            button.view_on(theme, backdrop),
        ],
    )
}

fn stage(theme: &Theme, ripple: Option<RippleSample>, progress: f32) -> Node {
    let panel = theme.scheme.surface_container;
    let on_screen =
        states(ripple, progress).map(|button| captioned(theme, button, theme.scheme.surface));
    let on_panel = row(
        props!(padding: SCREEN_MARGIN, gap: 2.0 * BLOCK_GAP, background: panel),
        on_a_panel(ripple, progress).map(|button| captioned(theme, button, panel)),
    );
    col(
        props!(background: theme.scheme.surface, flex: 1),
        [
            row(
                props!(
                    padding: SCREEN_MARGIN,
                    gap: 2.0 * BLOCK_GAP,
                    flex: 1,
                    wrap: true,
                ),
                on_screen,
            ),
            on_panel,
        ],
    )
}

#[scene(default)]
fn pill_button(ctx: &mut SceneCtx, ui: &mut Ui) {
    let pressed_ms = ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get();
    let progress = ctx.slider("Progress", 0.5, 0.0, 1.0, 0.05).get();
    let theme = Theme::default();
    // Pressed near the right end, so the masks have a ripple to hold back.
    let ripple = Ripple::from_hit(
        TouchHit {
            x: SETTINGS_WIDTH - 30.0,
            y: HEIGHT * 0.3,
            width: SETTINGS_WIDTH,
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
    ctx.node_stage(ui, Full, move || stage(&theme, ripple, progress));
}
