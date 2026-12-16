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

use bmc_wasm_sdk::*;

use crate::view::{deck_info_view, web_app_url};

struct DeckInfo {
    /// None while the Deck has no address.
    url: Option<String>,
}

#[widget]
impl Widget for DeckInfo {
    fn init(_: &Building<Self>) -> Self {
        Self {
            url: web_app_url(&network::info()),
        }
    }

    fn render(&mut self, _delta_ms: u32) {
        let size = widget_size();
        let root = deck_info_view(size, self.url.as_deref());
        let _ = render_ui(size.width, size.height, root);
    }

    fn on_wake(&mut self) {
        request_frame();
    }

    /// Also fires for a new SSID, which the widget does not show.
    fn on_network_update(&mut self) {
        let url = web_app_url(&network::info());
        if url != self.url {
            self.url = url;
            request_frame();
        }
    }
}
