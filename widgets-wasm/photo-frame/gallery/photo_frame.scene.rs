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

//! The photo at rest and with the overlay a tap shows, at every size.

use std::num::NonZeroUsize;

use bmc_gallery::prelude::*;
use photo_frame::Sizing;
use photo_frame::indicator::{MAX_PHOTOS, MAX_SEGMENTS, Position};
use photo_frame::no_photos::{WebApp, no_photos_view};
use photo_frame::samples::{self, PHOTOS};
use photo_frame::slideshow::Overlay;
use photo_frame::view::photo_view;

scene_meta! { title: "Widgets / Photo Frame" }

const SIZES: [(&str, (u32, u32)); 5] = [
    ("Fullscreen", (1_280, 480)),
    ("Large", (638, 480)),
    ("Medium", (638, 238)),
    ("Small", (317, 238)),
    ("BMM101", (480, 320)),
];

const OVERLAYS: [(&str, Overlay); 2] = [("Hidden", Overlay::Hidden), ("Shown", Overlay::Shown)];

const COUNTS: [usize; 8] = [
    2,
    samples::COUNT.get(),
    5,
    10,
    MAX_SEGMENTS.get(),
    MAX_SEGMENTS.get() + 1,
    20,
    MAX_PHOTOS.get(),
];

fn with_all<'a>(labels: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    ["All"].into_iter().chain(labels).collect()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "viewport sides are below 2^24 and exact in f32"
)]
#[scene(default)]
fn slideshow(ctx: &mut SceneCtx, ui: &mut Ui) {
    let overlay_labels = with_all(OVERLAYS.iter().map(|(label, _)| *label));
    let only_overlay = ctx
        .select("Overlay", &overlay_labels, 0)
        .get()
        .checked_sub(1);

    let count_labels: Vec<String> = COUNTS.iter().map(ToString::to_string).collect();
    let count_refs: Vec<&str> = count_labels.iter().map(String::as_str).collect();
    // Default to the longest list: a recipe's photo is matched
    // against the labels the default count drew.
    let count_at = ctx
        .select("Photo count", &count_refs, COUNTS.len() - 1)
        .get();
    let count = NonZeroUsize::new(COUNTS[count_at]).expect("BUG: every gallery count is positive");

    let index_labels: Vec<String> = (1..=count.get()).map(|n| n.to_string()).collect();
    let index_refs: Vec<&str> = index_labels.iter().map(String::as_str).collect();
    let index = ctx.select("Current photo", &index_refs, 0).get();

    let size_labels = with_all(SIZES.iter().map(|(label, _)| *label));
    let only_size = ctx.select("Size", &size_labels, 0).get().checked_sub(1);

    let sizing_labels: Vec<&str> = Sizing::ALL
        .iter()
        .map(|sizing| sizing.as_manifest_label())
        .collect();
    let sizing = Sizing::ALL[ctx.select("Sizing", &sizing_labels, 0).get()];

    let photo = &PHOTOS[index % PHOTOS.len()];
    let position = Position { index, count };
    ctx.wrapping_flow(
        ui,
        OVERLAYS
            .iter()
            .enumerate()
            .filter(|(at, _)| only_overlay.is_none_or(|wanted| wanted == *at))
            .flat_map(|(_, (overlay_label, overlay))| {
                SIZES
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| only_size.is_none_or(|wanted| wanted == *at))
                    .map(move |(_, (label, (width, height)))| {
                        titled(
                            format!("{overlay_label} · {label}"),
                            (*width, *height),
                            move || {
                                photo_view(
                                    |r| photo.draw(sizing, r),
                                    (*width as f32, *height as f32),
                                    position,
                                    *overlay,
                                )
                            },
                        )
                    })
            }),
    );
}

/// An address as long as a home network hands out, so its line is drawn near its widest.
const NETWORKS: [(&str, Option<&str>, Option<&str>); 3] = [
    (
        "Wi-Fi",
        Some("Braiins-Guest"),
        Some("http://192.168.100.142"),
    ),
    ("Ethernet", None, Some("http://192.168.100.142")),
    ("No address", None, None),
];

#[expect(
    clippy::cast_precision_loss,
    reason = "viewport sides are below 2^24 and exact in f32"
)]
#[scene]
fn no_photos(ctx: &mut SceneCtx, ui: &mut Ui) {
    let network_labels: Vec<&str> = NETWORKS.iter().map(|(label, ..)| *label).collect();
    let (_, ssid, url) = NETWORKS[ctx.select("Network", &network_labels, 0).get()];
    let web_app = WebApp {
        ssid: ssid.map(str::to_owned),
        url: url.map(str::to_owned),
    };
    ctx.wrapping_flow(
        ui,
        SIZES.iter().map(|(label, (width, height))| {
            let web_app = web_app.clone();
            titled(*label, (*width, *height), move || {
                no_photos_view((*width as f32, *height as f32), &web_app)
            })
        }),
    );
}
