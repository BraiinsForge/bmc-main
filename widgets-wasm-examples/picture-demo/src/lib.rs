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

//! Shows the picture a `file` param names, filling the widget.
//!
//! The picture is dropped on sleep and opened again on wake,
//! so the widget never holds one the host has released.

// Generated from `manifest.json` by `bmc-widget-codegen`; regenerate
// via `just wasm::gen picture-demo` after editing the manifest.
mod manifest_params;

use bmc_wasm_sdk::picture::{Picture, PictureOutcome};
use bmc_wasm_sdk::*;

use manifest_params::Params;

const MESSAGE_TEXT_SIZE: u32 = 24;
const LOADING: &str = "Loading the picture";

/// What the widget shows, and what it holds to get there.
enum View {
    /// No picture is picked.
    Unset,
    /// Asleep, or waiting for a dropped decode to give back the slot.
    Waiting,
    Opening(#[expect(dead_code, reason = "held only so that dropping it cancels the open")] Fetch),
    Decoding(ImageJobId),
    Shown(Picture),
    Failed,
}

enum Presence {
    OnScene,
    Dormant,
}

struct PictureDemo {
    presence: Presence,
    view: View,
    /// A decode the view dropped. The host runs one decode at a time
    /// and frees the slot only when its outcome lands, so no open
    /// starts until then.
    stale: Option<ImageJobId>,
}

impl PictureDemo {
    /// Drop whatever the view holds and open the picked picture again.
    fn reopen(&mut self) {
        if let View::Decoding(job) = self.view {
            self.stale = Some(job);
        }
        self.view = View::Waiting;
        self.open();
    }

    fn open(&mut self) {
        if matches!(self.presence, Presence::OnScene) && self.stale.is_none() {
            self.view = match Params::current().picture {
                None => View::Unset,
                Some(file) => match file.open(self, Self::on_opened) {
                    Ok(fetch) => View::Opening(fetch),
                    Err(_) => View::Failed,
                },
            };
        }
        request_frame();
    }

    fn on_opened(&mut self, response: &FetchResponse) {
        let size = widget_size();
        self.view = match response.body_ref().filter(|_| response.ok()) {
            Some(body) => {
                let fit = Fit::Cover {
                    w: size.width,
                    h: size.height,
                };
                match Picture::decode(self, body, fit, Self::on_picture) {
                    Ok(job) => View::Decoding(job),
                    Err(_) => View::Failed,
                }
            }
            None => View::Failed,
        };
        request_frame();
    }

    fn on_picture(&mut self, job: ImageJobId, outcome: PictureOutcome) {
        if self.stale == Some(job) {
            self.stale = None;
            self.open();
            return;
        }
        if let View::Decoding(current) = self.view
            && current == job
        {
            self.view = match outcome {
                PictureOutcome::Ready(picture) => View::Shown(picture),
                PictureOutcome::Failed => View::Failed,
                PictureOutcome::WhileDormant => View::Waiting,
            };
            request_frame();
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "viewport dimensions are < 2^24 and exact in f32"
)]
fn picture_view(bitmap: BitmapId, size: WidgetSize) -> Node {
    col(
        props!(background: BLACK),
        [canvas(
            props!(flex: 1.0),
            vec![Draw::bitmap_id(
                0.0,
                0.0,
                size.width as f32,
                size.height as f32,
                Some(bitmap),
            )],
        )],
    )
}

fn message_view(message: &str) -> Node {
    col(
        props!(background: BLACK),
        [center(
            props!(flex: 1.0),
            [text(
                message.to_owned(),
                style!(
                    size: MESSAGE_TEXT_SIZE,
                    weight: FontWeight::REGULAR,
                    color: GRAY_30,
                    line_height: 1.0
                ),
            )],
        )],
    )
}

#[widget]
impl Widget for PictureDemo {
    // The host wakes a widget before its first frame,
    // so the first open waits for `on_wake`; one made here would go unused.
    fn init(_me: &Building<Self>) -> Self {
        Self {
            presence: Presence::Dormant,
            view: View::Waiting,
            stale: None,
        }
    }

    fn render(&mut self, _delta_ms: u32) {
        let size = widget_size();
        let root = match &self.view {
            View::Shown(picture) => match picture.id() {
                Some(bitmap) => picture_view(bitmap, size),
                None => message_view(LOADING),
            },
            View::Unset => message_view("Pick a picture in the widget settings"),
            View::Waiting | View::Opening(_) | View::Decoding(_) => message_view(LOADING),
            View::Failed => message_view("The picture cannot be shown"),
        };
        let _ = render_ui(size.width, size.height, root);
    }

    fn on_sleep(&mut self) {
        self.presence = Presence::Dormant;
        self.reopen();
    }

    fn on_wake(&mut self) {
        self.presence = Presence::OnScene;
        self.reopen();
    }

    // A package migration resends params with the picture unchanged;
    // reopening it would decode the same picture again for nothing.
    fn on_params_update(&mut self) {
        let picked = Params::current().picture;
        if Params::previous().is_none_or(|previous| previous.picture != picked) {
            self.reopen();
        } else {
            request_frame();
        }
    }
}
