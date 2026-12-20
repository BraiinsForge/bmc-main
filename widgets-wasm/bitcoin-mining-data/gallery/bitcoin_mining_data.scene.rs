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

use bitcoin_mining_data::model::{SizeBucket, size_bucket};
use bitcoin_mining_data::screens::{ViewData, bitcoin_mining_view, fixtures};
use bmc_gallery::prelude::*;

scene_meta! { title: "Widgets / Bitcoin Mining Data" }

const BUCKETS: [(SizeBucket, &str); 5] = [
    (SizeBucket::Full, "Fullscreen"),
    (SizeBucket::Large, "Large"),
    (SizeBucket::Medium, "Medium"),
    (SizeBucket::Small, "Small"),
    (SizeBucket::Bmm101, "BMM101"),
];

const BMM100_VIEWPORT: (u32, u32) = (320, 240);

fn only_size(ctx: &mut SceneCtx) -> Option<SizeBucket> {
    match ctx
        .select(
            "Size",
            &["All", "Fullscreen", "Large", "Medium", "Small", "BMM101"],
            0,
        )
        .get()
    {
        1 => Some(SizeBucket::Full),
        2 => Some(SizeBucket::Large),
        3 => Some(SizeBucket::Medium),
        4 => Some(SizeBucket::Small),
        5 => Some(SizeBucket::Bmm101),
        _ => None,
    }
}

fn size_stages<Build: FnOnce() -> Node>(
    ctx: &mut SceneCtx,
    ui: &mut Ui,
    mut view: impl FnMut(SizeBucket) -> Build,
) {
    let only = only_size(ctx);
    system_settings(ctx);
    ctx.wrapping_flow(
        ui,
        BUCKETS
            .into_iter()
            .filter(|(bucket, _)| only.is_none_or(|wanted| wanted == *bucket))
            .map(|(bucket, label)| titled(label, bucket.design_size(), view(bucket))),
    );
}

/// One state's fixture, built for whichever bucket the viewport snaps to.
type StateFixture = fn(SizeBucket) -> ViewData;

/// Every state at 320x240, which [`size_stages`] cannot reach:
/// it stages each bucket at its design size, and BMM100 has no bucket of its own.
const BMM100_STATES: [(&str, StateFixture); 9] = [
    ("Healthy", fixtures::healthy),
    ("Loading", fixtures::loading),
    ("Failed", fixtures::failed),
    ("Stale", fixtures::stale),
    ("Rate Limited", fixtures::rate_limited),
    ("Extremes", fixtures::extremes),
    ("Unit Rollover", fixtures::unit_rollover),
    ("Flat History", fixtures::flat_history),
    ("Near Adjustment", fixtures::near_adjustment),
];

#[scene("BMM100")]
fn bmm100(ctx: &mut SceneCtx, ui: &mut Ui) {
    let state_labels: Vec<&str> = BMM100_STATES.iter().map(|(label, _)| *label).collect();
    let state = ctx.select("State", &state_labels, 0).get();
    let build_state = BMM100_STATES[state].1;
    system_settings(ctx);
    let (width, height) = BMM100_VIEWPORT;
    let bucket = size_bucket(width, height);
    ctx.node_stage(ui, BMM100_VIEWPORT, move || {
        bitcoin_mining_view(&build_state(bucket))
    });
}

#[scene(default)]
fn healthy(ctx: &mut SceneCtx, ui: &mut Ui) {
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::healthy(bucket))
    });
}

#[scene]
fn loading(ctx: &mut SceneCtx, ui: &mut Ui) {
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::loading(bucket))
    });
}

#[scene]
fn failed(ctx: &mut SceneCtx, ui: &mut Ui) {
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::failed(bucket))
    });
}

#[scene]
fn stale(ctx: &mut SceneCtx, ui: &mut Ui) {
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::stale(bucket))
    });
}

#[scene]
fn rate_limited(ctx: &mut SceneCtx, ui: &mut Ui) {
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::rate_limited(bucket))
    });
}

#[scene]
fn extremes(ctx: &mut SceneCtx, ui: &mut Ui) {
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::extremes(bucket))
    });
}

#[scene]
fn unit_rollover(ctx: &mut SceneCtx, ui: &mut Ui) {
    ui.label("Values just below unit boundaries must promote when rounding would display 1000 of the lower unit.");
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::unit_rollover(bucket))
    });
}

#[scene]
fn near_adjustment(ctx: &mut SceneCtx, ui: &mut Ui) {
    ui.label(
        "A time within the hour of an adjustment keeps to one line; the row's label gives way.",
    );
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::near_adjustment(bucket))
    });
}

#[scene]
fn flat_history(ctx: &mut SceneCtx, ui: &mut Ui) {
    ui.label("Multi-sample flat histories must stay vertically centered.");
    size_stages(ctx, ui, |bucket| {
        move || bitcoin_mining_view(&fixtures::flat_history(bucket))
    });
}
