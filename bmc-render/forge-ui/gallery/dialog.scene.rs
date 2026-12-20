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

//! The dialog in each size its viewports give it, with a switch under its text,
//! and as a form over the whole Deck.

use std::time::Duration;

use bmc_forge_ui::dialog::{self, DialogBody, DialogSize};
use bmc_forge_ui::motion::{Ripple, RippleSample};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::shape::RADIUS_LARGE;
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL};
use bmc_forge_ui::{Availability, Dialog, PillButton, Switch, Theme, Toggle, TypeRole, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Dialog" }

const LAYOUTS: [&str; 4] = ["large-and-round", "medium-and-small", "control", "form"];
/// The form's Save, disabled as it is until the form is valid.
const SAVE: [&str; 2] = ["enabled", "disabled"];
const DECK: (f32, f32) = (1_280.0, 480.0);
const ROUND: f32 = 480.0;
const DIAL_RADIUS: f32 = 176.0;
const FORM_SIZE: (f32, f32) = (952.0, 440.0);
const FORM_COLUMN: f32 = 464.0;

fn rectangle(width: f32, height: f32) -> dialog::Viewport {
    dialog::Viewport {
        width,
        height,
        shape: ViewportShape::Rectangular,
    }
}

/// Tiles for the dialog to dim, some lit in the accent.
fn page(theme: &Theme, width: f32, height: f32) -> Node {
    let tile = |name, lit| {
        let fill = if lit {
            theme.accent.primary_container
        } else {
            theme.scheme.surface_container_highest
        };
        col(
            props!(flex: 1, padding: BLOCK_GAP, background: fill, border_radius: RADIUS_LARGE),
            [text(name, TypeRole::LABEL.style(theme.scheme.on_surface))],
        )
    };
    col(
        props!(width: width, height: height, padding: BLOCK_GAP, gap: GAP_SMALL, background: theme.scheme.surface),
        [
            row(
                props!(flex: 1, gap: GAP_SMALL),
                [tile("Kitchen", true), tile("Living room", false)],
            ),
            row(
                props!(flex: 1, gap: GAP_SMALL),
                [tile("Hall", false), tile("Bedroom", true)],
            ),
        ],
    )
}

fn confirmation(pending: Option<&str>, cancel_ripple: Option<RippleSample>) -> Dialog<'_> {
    Dialog {
        key: "confirm",
        title: Some("Delete alarm?"),
        body: DialogBody::Text("The 06:30 alarm will be removed. This can't be undone."),
        leading: None,
        actions: vec![
            PillButton {
                ripple: cancel_ripple,
                ..PillButton::new("Cancel", "cancel")
            },
            PillButton {
                emphasis: Emphasis::Filled,
                pending,
                ..PillButton::new("Delete", "delete")
            },
        ],
        outside_key: Some("outside"),
    }
}

fn in_viewport(theme: &Theme, viewport: dialog::Viewport, dialog: &Dialog<'_>) -> Node {
    let radius = match viewport.shape {
        ViewportShape::Round => viewport.width / 2.0,
        ViewportShape::Rectangular => 0.0,
    };
    let page = page(theme, viewport.width, viewport.height);
    col(
        props!(width: viewport.width, height: viewport.height, border_radius: radius, background: theme.scheme.surface),
        [dialog.view(theme, page, viewport)],
    )
}

fn sizes(theme: &Theme, layout: &str) -> Node {
    let round = dialog::Viewport {
        width: ROUND,
        height: ROUND,
        shape: ViewportShape::Round,
    };
    // Cancel pressed near its right end, so the shot shows its ends masked in the panel's colour.
    let pressed = Ripple::from_hit(
        TouchHit {
            x: 100.0,
            y: 14.0,
            width: 120.0,
            height: 48.0,
        },
        Duration::ZERO,
    );
    let viewports = if layout == "large-and-round" {
        vec![(rectangle(638.0, 480.0), None, None), (round, None, None)]
    } else {
        vec![
            (rectangle(638.0, 238.0), Some("Deleting…"), None),
            (
                rectangle(317.0, 238.0),
                None,
                pressed.sample(Duration::from_millis(300)),
            ),
        ]
    };
    row(
        props!(gap: BLOCK_GAP, flex: 1, background: theme.scheme.surface_container_low),
        viewports.into_iter().map(|(viewport, pending, ripple)| {
            in_viewport(theme, viewport, &confirmation(pending, ripple))
        }),
    )
}

/// A confirmation with a switch and its label under the text, where it fits and where it fills.
fn with_control(theme: &Theme) -> Node {
    let scheme = &theme.scheme;
    let viewports = [rectangle(638.0, 480.0), rectangle(638.0, 238.0)];
    row(
        props!(gap: BLOCK_GAP, flex: 1, background: scheme.surface_container_low),
        viewports.map(|viewport| {
            let label_role = DialogSize::with_control(viewport).body_role();
            let control = row(
                props!(gap: GAP_SMALL, cross_align: CrossAlign::Center),
                [
                    Switch {
                        state: Toggle::On,
                        availability: Availability::Enabled,
                        key: "keep-a-copy",
                    }
                    .view(theme),
                    text(
                        "Keep a copy of the alarm in the archive",
                        label_role.style(scheme.on_surface),
                    ),
                ],
            );
            let dialog = Dialog {
                body: DialogBody::TextAndControl {
                    text: "The 06:30 alarm will be removed.",
                    control,
                },
                ..confirmation(None, None)
            };
            in_viewport(theme, viewport, &dialog)
        }),
    )
}

/// A form dialog of an editor's size, with placeholders for what its content draws itself.
fn form(theme: &Theme, save: Availability) -> Node {
    let scheme = &theme.scheme;
    let viewport = rectangle(DECK.0, DECK.1);
    let placeholder = |height| {
        col(
            props!(height: height, background: scheme.surface_container_highest, border_radius: RADIUS_LARGE),
            [],
        )
    };
    let title_role = DialogSize::from_viewport(viewport).title_role();
    let column = col(
        props!(width: FORM_COLUMN, gap: BLOCK_GAP),
        [
            row(
                props!(cross_align: CrossAlign::End, wrap: true),
                [
                    text("Edit alarm", title_role.style(scheme.on_surface)),
                    spacer(1.0),
                    text(
                        "Rings in 9h 30m",
                        TypeRole::BODY_SMALL.style(scheme.on_surface_variant),
                    ),
                ],
            ),
            placeholder(96.0),
            placeholder(56.0),
        ],
    );
    let dial = col(
        props!(
            width: 2.0 * DIAL_RADIUS,
            height: 2.0 * DIAL_RADIUS,
            border_radius: DIAL_RADIUS,
            background: scheme.surface_container_highest,
        ),
        [],
    );
    let editor = Dialog {
        key: "editor",
        title: None,
        body: DialogBody::Form {
            content: row(
                props!(justify_content: Justify::SpaceBetween),
                [column, dial],
            ),
            size: FORM_SIZE,
            actions_width: FORM_COLUMN,
        },
        leading: Some(PillButton {
            icon: ensure_registered(&icons::DELETE),
            ..PillButton::new("Delete", "delete")
        }),
        actions: vec![
            PillButton::new("Cancel", "cancel"),
            PillButton {
                emphasis: Emphasis::Filled,
                availability: save,
                ..PillButton::new("Save", "save")
            },
        ],
        outside_key: None,
    };
    in_viewport(theme, viewport, &editor)
}

#[scene(default)]
fn dialog(ctx: &mut SceneCtx, ui: &mut Ui) {
    let layout = LAYOUTS[ctx.select("Layout", &LAYOUTS, 0).get()];
    let save = if ctx.select("Save", &SAVE, 0).get() == 1 {
        Availability::Disabled
    } else {
        Availability::Enabled
    };
    let theme = Theme::default();
    ctx.node_stage(ui, Full, move || match layout {
        "form" => form(&theme, save),
        "control" => with_control(&theme),
        _ => sizes(&theme, layout),
    });
}
