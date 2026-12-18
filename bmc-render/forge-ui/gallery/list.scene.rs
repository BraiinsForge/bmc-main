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

use std::time::Duration;

use bmc_forge_ui::list::{RowForm, RowSize, Trailing};
use bmc_forge_ui::motion::{Ripple, RippleSample};
use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, ListGroup, ListRow, Theme, Toggle, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / List" }

const WIDTH: f32 = 600.0;
const BASE: ListRow<'static> = ListRow {
    icon: None,
    title: "",
    supporting: None,
    size: RowSize::Compact,
    trailing: Trailing::None,
    availability: Availability::Enabled,
    ripple: None,
    key: "",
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
        size: RowSize::Tall,
        trailing: Trailing::Switch {
            state: Toggle::Off,
            key: "",
        },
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
    let ripple = Ripple::from_hit(
        TouchHit {
            x: WIDTH * 0.9,
            y: RowSize::Compact.height() * 0.8,
            width: WIDTH,
            height: RowSize::Compact.height(),
        },
        Duration::ZERO,
    );
    let ripple = ripple.sample(Duration::from_millis(u64::from(pressed_ms)));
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
                        [
                            lone().view(&theme),
                            supporting().view(&theme),
                            alarms().view(&theme),
                        ],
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
                trailing: Trailing::Switch {
                    state: Toggle::On,
                    key: "led-switch",
                },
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
            ListRow {
                title: "IP address",
                trailing: Trailing::Value("192.168.1.42"),
                key: "value only",
                ..BASE
            },
        ],
    }
}

/// A row with a supporting line, disabled: it stands tall on its own.
fn supporting() -> ListGroup<'static> {
    ListGroup {
        width: WIDTH,
        rows: vec![ListRow {
            icon: ensure_registered(&icons::RESTART),
            title: "Restart",
            supporting: Some("Not available on this Deck"),
            availability: Availability::Disabled,
            key: "supporting",
            ..BASE
        }],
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

/// Tall rows, the height of an alarm's, one disabled.
fn alarms() -> ListGroup<'static> {
    ListGroup {
        width: WIDTH,
        rows: vec![
            ListRow {
                title: "06:30",
                size: RowSize::Tall,
                trailing: Trailing::Switch {
                    state: Toggle::On,
                    key: "alarm-1-switch",
                },
                key: "alarm-1",
                ..BASE
            },
            ListRow {
                title: "08:00",
                size: RowSize::Tall,
                trailing: Trailing::Switch {
                    state: Toggle::Off,
                    key: "alarm-2-switch",
                },
                availability: Availability::Disabled,
                key: "alarm-2",
                ..BASE
            },
        ],
    }
}
