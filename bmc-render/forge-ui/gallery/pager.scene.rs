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

//! The pager beside a page of alarm-height rows, on its first page, a middle one and its last.

use bmc_forge_ui::list::{RowForm, Trailing};
use bmc_forge_ui::pager::PagerArrow;
use bmc_forge_ui::spacing::{BLOCK_GAP, ROW_GAP, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, ListGroup, ListRow, Pager, Theme, icons};
use bmc_gallery::prelude::*;

scene_meta! { title: "Forge UI / Pager" }

const ROW_HEIGHT: f32 = 88.0;
const ROWS_PER_PAGE: u8 = 4;
const LIST_WIDTH: f32 = 800.0;

#[scene(default)]
fn pager(ctx: &mut SceneCtx, ui: &mut Ui) {
    let theme = Theme::default();
    let list_height = f32::from(ROWS_PER_PAGE) * (ROW_HEIGHT + ROW_GAP) - ROW_GAP;
    ctx.node_stage(ui, Full, move || {
        let up = ensure_registered(&icons::CHEVRON_UP);
        let down = ensure_registered(&icons::CHEVRON_DOWN);
        let pager = |page, label, key_up, key_down| {
            Pager {
                page,
                count: 3,
                label,
                up: PagerArrow {
                    icon: up,
                    ripple: None,
                    key: key_up,
                },
                down: PagerArrow {
                    icon: down,
                    ripple: None,
                    key: key_down,
                },
                height: list_height,
            }
            .view(&theme)
            .expect("BUG: three pages show a pager")
        };
        let rows = ["06:30", "07:15", "08:00", "09:45"].map(|time| ListRow {
            icon: None,
            title: time,
            supporting: Some("Weekdays"),
            trailing: Trailing::None,
            availability: Availability::Enabled,
            ripple: None,
            key: time,
            height: ROW_HEIGHT,
            form: RowForm::Content,
        });
        row(
            props!(padding: SCREEN_MARGIN, gap: BLOCK_GAP, background: theme.scheme.surface, flex: 1),
            [
                ListGroup {
                    rows: rows.to_vec(),
                    width: LIST_WIDTH,
                }
                .view(&theme),
                pager(0, "1/3", "first-up", "first-down"),
                pager(1, "2/3", "middle-up", "middle-down"),
                pager(2, "3/3", "last-up", "last-down"),
            ],
        )
    });
}
