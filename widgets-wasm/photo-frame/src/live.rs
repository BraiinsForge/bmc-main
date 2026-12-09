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

use std::num::NonZeroUsize;

use bmc_wasm_sdk::picture::{Picture, PictureOutcome};
use bmc_wasm_sdk::*;

use crate::indicator::Position;
use crate::landing::Failed;
use crate::loader::{Loader, PREVIEW_DIVISOR, Scale, Wanted};
use crate::manifest_params::{Params, Sizing};
use crate::no_photos::{WebApp, no_photos_view};
use crate::slideshow::{self, NextFrame, Slideshow};
use crate::view::{draw_picture, message_view, photo_view, touch_of};

const LOADING: &str = "Loading the photos";
const ALL_FAILED: &str = "The photos cannot be shown";

enum Presence {
    OnScene,
    Dormant,
}

#[expect(
    clippy::cast_precision_loss,
    reason = "image sides are below 2^24 and exact in f32"
)]
fn aspect_of(width: u32, height: u32) -> f32 {
    width as f32 / height as f32
}

struct PhotoFrame {
    slideshow: Slideshow,
    presence: Presence,
    loader: Loader<FileRef, Picture, Fetch, ImageJobId>,
    failed: Failed<FileRef>,
}

impl PhotoFrame {
    fn want(&mut self, wanted: Option<Wanted<FileRef>>) {
        let Some((file, scale)) = self.loader.want(wanted) else {
            return;
        };
        if let Ok(fetch) = file.open(self, Self::on_opened) {
            self.loader.opening(file, scale, fetch);
        } else {
            self.fail(file, scale);
            request_frame();
        }
    }

    /// A photo that fails at full size is left out,
    /// without moving the slideshow off another photo.
    /// A failed preview is not: the full picture may already be up.
    fn fail(&mut self, file: FileRef, scale: Scale) {
        match scale {
            Scale::Full => {
                let landing = self
                    .failed
                    .add(file, &Params::current().photos, &self.slideshow);
                landing.apply_to(&mut self.slideshow);
            }
            Scale::Preview => self.loader.preview_failed(file),
        }
    }

    fn on_opened(&mut self, response: &FetchResponse) {
        let Some((file, scale)) = self.loader.answered() else {
            return;
        };
        let viewport = widget_viewport();
        let divisor = match scale {
            Scale::Full => 1,
            Scale::Preview => PREVIEW_DIVISOR,
        };
        let (w, h) = (
            (viewport.width / divisor).max(1),
            (viewport.height / divisor).max(1),
        );
        let fit = match Params::current().sizing {
            Sizing::Contain => Fit::Within { w, h },
            Sizing::Cover => Fit::Cover { w, h },
        };
        let decode = response
            .body_ref()
            .filter(|_| response.ok())
            .and_then(|body| {
                let dimensions = host::image_dimensions_ref(&body).filter(|dimensions| {
                    dimensions.width > 0
                        && dimensions.height > 0
                        && u64::from(dimensions.width) * u64::from(dimensions.height)
                            <= dimensions.max_source_pixels
                })?;
                let aspect = aspect_of(dimensions.width, dimensions.height);
                Some((aspect, Picture::decode(self, body, fit, Self::on_picture)))
            });
        if let Some((aspect, Ok(id))) = decode {
            self.loader.decoding(file, scale, id, aspect);
        } else {
            self.fail(file, scale);
        }
        request_frame();
    }

    fn on_picture(&mut self, id: ImageJobId, outcome: PictureOutcome) {
        match outcome {
            PictureOutcome::Ready(picture) => self.loader.landed(id, picture),
            PictureOutcome::Failed => {
                if let Some((file, scale)) = self.loader.failed(id) {
                    self.fail(file, scale);
                }
            }
            // Opened again on wake.
            PictureOutcome::WhileDormant => {
                self.loader.failed(id);
            }
        }
        request_frame();
    }
}

#[widget]
impl Widget for PhotoFrame {
    // The host wakes a widget before its first frame,
    // so the first open waits for `on_wake`; one made here would go unused.
    fn init(_: &Building<Self>) -> Self {
        Self {
            slideshow: Slideshow::START,
            presence: Presence::Dormant,
            loader: Loader::EMPTY,
            failed: Failed::default(),
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "viewport sides are below 2^24 and exact in f32"
    )]
    fn render(&mut self, delta_ms: u32) {
        let params = Params::current();
        let usable = self.failed.usable(&params.photos);
        let viewport = widget_viewport();
        let size = (viewport.width as f32, viewport.height as f32);
        let Some(count) = NonZeroUsize::new(usable.len()) else {
            self.want(None);
            let root = if params.photos.is_empty() {
                no_photos_view(size, &WebApp::on(network::info()))
            } else {
                message_view(ALL_FAILED)
            };
            let _ = render_ui(viewport.width, viewport.height, root);
            return;
        };
        let interval_ms = slideshow::interval_ms(params.interval_seconds);
        let frame = self.slideshow.frame(delta_ms, interval_ms, count);
        if matches!(self.presence, Presence::OnScene) {
            self.want(Some(Wanted::at(&usable, frame.index, frame.step)));
            self.slideshow.seen(self.loader.up());
        }
        let shown = self
            .loader
            .shown()
            .and_then(|decoded| Some((decoded.picture.id()?, decoded.aspect)));
        let root = match shown {
            Some((bitmap, aspect)) => photo_view(
                |r| draw_picture(bitmap, params.sizing, aspect, r),
                size,
                Position {
                    index: frame.index,
                    count,
                },
                frame.overlay,
            ),
            None => message_view(LOADING),
        };
        let result = render_ui(viewport.width, viewport.height, root);
        match self.slideshow.after(touch_of(&result), interval_ms, count) {
            NextFrame::Now => request_frame(),
            NextFrame::After(delay_ms) => request_frame_after(delay_ms),
            NextFrame::Idle => {}
        }
    }

    /// The host renders on touch only when asked.
    fn on_touch(&mut self) {
        self.slideshow.press();
        request_frame();
    }

    fn on_sleep(&mut self) {
        self.presence = Presence::Dormant;
        self.loader.sleep();
    }

    fn on_wake(&mut self) {
        self.presence = Presence::OnScene;
        self.slideshow.wake();
        request_frame();
    }

    fn on_network_update(&mut self) {
        if Params::current().photos.is_empty() {
            request_frame();
        }
    }

    // A package migration resends the photos unchanged:
    // a photo that failed would fail again.
    fn on_params_update(&mut self) {
        let Params { photos, sizing, .. } = Params::current();
        let previous = Params::previous();
        if previous
            .as_ref()
            .is_some_and(|previous| previous.sizing != sizing)
        {
            self.loader.refit();
            self.slideshow.forget_tap();
        }
        let before = previous.map(|previous| previous.photos);
        if before.as_ref() != Some(&photos) {
            let before = before.unwrap_or_default();
            let landing = self.failed.edited(&before, &photos, &self.slideshow);
            landing.apply_to(&mut self.slideshow);
            self.slideshow.forget_tap();
        }
        request_frame();
    }
}
