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

//! Grouped list rows with every kind of trailing part, pressed and disabled.

use bmc_forge_ui::list::{RowForm, Trailing};
use bmc_forge_ui::motion::{Ripple, RippleSample};
use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, ListGroup, ListRow, Switch, Theme, Toggle, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / List" }

const WIDTH: f32 = 600.0;
const ONE_LINE: f32 = 64.0;
const TWO_LINES: f32 = 88.0;
const BASE: ListRow<'static> = ListRow {
    icon: None,
    title: "",
    supporting: None,
    trailing: Trailing::None,
    availability: Availability::Enabled,
    ripple: None,
    key: "",
    height: ONE_LINE,
    form: RowForm::Content,
};

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the slider steps through whole, positive milliseconds"
)]
fn ms(slider: f32) -> u32 {
    slider as u32
}

/// Four alarm rows waiting for their data.
fn loading() -> ListGroup<'static> {
    let row = ListRow {
        supporting: Some(""),
        trailing: Trailing::Switch(Switch {
            state: Toggle::Off,
            availability: Availability::Enabled,
            key: "",
        }),
        height: TWO_LINES,
        form: RowForm::Skeleton,
        ..BASE
    };
    ListGroup {
        width: WIDTH,
        rows: vec![row; 4],
    }
}

const ALARMS: [&str; 2] = ["loaded", "skeleton"];

#[scene(default)]
fn list(ctx: &mut SceneCtx, ui: &mut Ui) {
    let pressed_ms = ms(ctx
        .slider("Pressed for (ms)", 300.0, 0.0, 700.0, 10.0)
        .get());
    let skeleton = ctx.select("Alarms", &ALARMS, 0).get() == 1;
    let theme = Theme::default();
    // Pressed near the right end, so the shot shows the ripple cut at the rounding.
    let mut ripple = Ripple::from_hit(TouchHit {
        x: WIDTH * 0.9,
        y: ONE_LINE * 0.8,
        width: WIDTH,
        height: ONE_LINE,
    });
    ripple.advance(pressed_ms);
    let ripple = ripple.sample();
    ctx.node_stage(ui, Full, move || {
        row(
            props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                settings(ripple).view(&theme),
                if skeleton {
                    loading().view(&theme)
                } else {
                    col(
                        props!(gap: BLOCK_GAP),
                        [lone().view(&theme), alarms().view(&theme)],
                    )
                },
            ],
        )
    });
}

/// Rows that open pages or switch something, one of them pressed.
fn settings(ripple: Option<RippleSample>) -> ListGroup<'static> {
    let chevron = ensure_registered(&icons::CHEVRON_RIGHT);
    ListGroup {
        width: WIDTH,
        rows: vec![
            ListRow {
                icon: ensure_registered(&icons::COG),
                title: "Language",
                trailing: Trailing::Navigate {
                    value: Some("English"),
                    chevron,
                },
                key: "language",
                ..BASE
            },
            ListRow {
                icon: ensure_registered(&icons::LIGHTBULB_OUTLINE),
                title: "LED follows the alarm",
                trailing: Trailing::Switch(Switch {
                    state: Toggle::On,
                    availability: Availability::Enabled,
                    key: "led-switch",
                }),
                key: "led",
                ..BASE
            },
            ListRow {
                icon: ensure_registered(&icons::RESTART),
                title: "Pressed",
                trailing: Trailing::Navigate {
                    value: None,
                    chevron,
                },
                ripple,
                key: "pressed",
                ..BASE
            },
            ListRow {
                title: "Wi-Fi",
                trailing: Trailing::Navigate {
                    value: Some("A network whose name runs on past the row's end"),
                    chevron,
                },
                key: "long value",
                ..BASE
            },
            ListRow {
                title: "A title long enough to run out of room before the value",
                trailing: Trailing::Navigate {
                    value: Some("A value as long"),
                    chevron,
                },
                key: "long",
                ..BASE
            },
        ],
    }
}

fn lone() -> ListGroup<'static> {
    ListGroup {
        width: WIDTH,
        rows: vec![ListRow {
            title: "A row alone",
            key: "alone",
            ..BASE
        }],
    }
}

/// Two-line rows the height of an alarm's, one disabled.
fn alarms() -> ListGroup<'static> {
    ListGroup {
        width: WIDTH,
        rows: vec![
            ListRow {
                title: "06:30",
                supporting: Some("Weekdays · in 9h 12m"),
                trailing: Trailing::Switch(Switch {
                    state: Toggle::On,
                    availability: Availability::Enabled,
                    key: "alarm-1-switch",
                }),
                key: "alarm-1",
                height: TWO_LINES,
                ..BASE
            },
            ListRow {
                title: "08:00",
                supporting: Some("Needs the clock set"),
                trailing: Trailing::Switch(Switch {
                    state: Toggle::Off,
                    availability: Availability::Disabled,
                    key: "alarm-2-switch",
                }),
                availability: Availability::Disabled,
                key: "alarm-2",
                height: TWO_LINES,
                ..BASE
            },
        ],
    }
}
