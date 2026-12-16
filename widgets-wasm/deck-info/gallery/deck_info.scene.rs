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

//! The widget at every size, with the Deck's address and without one.

use bmc_gallery::prelude::*;
use bmc_wasm_sdk::WidgetSize;
use deck_info::view::deck_info_view;

scene_meta! { title: "Widgets / Deck Info" }

const SIZES: [(&str, (u32, u32)); 4] = [
    ("Fullscreen", (1_280, 480)),
    ("Large", (638, 480)),
    ("Medium", (638, 238)),
    ("Small", (317, 238)),
];

/// An address as long as a home network hands out, so its line is drawn near its widest.
const NETWORKS: [(&str, Option<&str>); 2] = [
    ("Address", Some("http://192.168.100.142")),
    ("No address", None),
];

#[scene(default)]
fn deck_info(ctx: &mut SceneCtx, ui: &mut Ui) {
    let network_labels: Vec<&str> = NETWORKS.iter().map(|(label, _)| *label).collect();
    let (_, url) = NETWORKS[ctx.select("Network", &network_labels, 0).get()];
    ctx.wrapping_flow(
        ui,
        SIZES.iter().map(|(label, (width, height))| {
            titled(*label, (*width, *height), move || {
                deck_info_view(WidgetSize::from_dimensions(*width, *height), url)
            })
        }),
    );
}
