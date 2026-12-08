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

use std::cell::RefCell;
use std::time::{Duration, Instant};

use bmc_render::interaction::{Rect, Stroke, StrokeEnd};
use bmc_render::renderer::test_support::ShapingRecorder;
use bmc_render::tree::TouchHit;
use bmc_render::ui::{AnimProperty, AnimationDef, Color, Draw, Node};

use super::bar::bar_over;
use super::{
    Applied, CANCEL_KEY, CONFIRM_KEY, DELETE_ACCELERATE_AT, FIELD_KEY, FIELD_PAD, FRect,
    KEY_REPEAT_INTERVAL_MS, KEY_REPEAT_START_MS, KeySet, KeyboardIcons, KeyboardInput,
    KeyboardTree, LONG_PRESS_MS, RELEASE_FADE_MS, SHOW_KEY, Scale, THUMB_HIDE_MS, THUMB_KEY,
    key_id, letters_touch_key, multi_tap_touch_key, number_pad_touch_key, text_width,
};
use crate::layout::{ALL_LAYOUTS, KeyCode, LayerId, NUMBER_PAD, PhoneDigit};
use crate::sound::SilentSink;
use crate::theme::KeyStyle;
use crate::{KeyboardResult, KeyboardState, KeyboardTheme, MASK, MULTI_TAP_MS, REVEAL_MS};
// Reached as `super::…` from the topic modules below.
use super::bar::BarFill;
use super::{BarLayout, LongPressState, MAX_REPEATS_PER_FRAME, POPUP_PAD_RATIO};

mod drawing;
mod field;
mod keys;
mod long_press;
mod phone_pad;
mod repeat;

fn type_text(state: &mut KeyboardState, text: &str) {
    for ch in text.chars() {
        state.insert_char(ch);
        apply(state, KeyboardInput::default());
    }
}

fn keyboard() -> KeyboardTree<'static> {
    KeyboardTree {
        layout: ALL_LAYOUTS[0],
        key_set: KeySet::Full,
        theme: &KeyboardTheme::CARBON_DARK,
        icons: KeyboardIcons::default(),
        width: 1_280.0,
        height: 480.0,
    }
}

fn state() -> KeyboardState {
    KeyboardState::for_text("", "Device name", "Name")
}

fn multiline() -> KeyboardState {
    KeyboardState::for_multiline_text("", "Note", "Text")
}

fn password() -> KeyboardState {
    KeyboardState::for_password("", "Wi-Fi password", "Password")
}

/// The id of the first letters-layer key whose code `matches`.
fn id_of(matches: impl Fn(KeyCode) -> bool) -> String {
    letters_touch_key(ALL_LAYOUTS[0], matches)
        .expect("BUG: the US layout's letters layer has the key")
}

fn tapped(id: &str) -> KeyboardInput<'_> {
    tapped_at(id, 10.0)
}

/// A finger lifted on `id`, `x` from its left edge.
fn tapped_at(id: &str, x: f32) -> KeyboardInput<'_> {
    KeyboardInput {
        click: Some((id, hit_at(x))),
        ..KeyboardInput::default()
    }
}

/// A finger held on `id`, `x` from its left edge.
fn held_on(id: &str, x: f32) -> KeyboardInput<'_> {
    KeyboardInput {
        held: Some((id, hit_at(x))),
        ..KeyboardInput::default()
    }
}

/// One finger on the field, played frame by frame as a host resolves it
/// into strokes, each position `x` from the field's left edge.
struct Finger {
    tree: KeyboardTree<'static>,
    key: &'static str,
    // Where the last frame left it, while it is down.
    at: Option<f32>,
}

impl Finger {
    fn new() -> Self {
        Self::on(keyboard())
    }

    fn on(tree: KeyboardTree<'static>) -> Self {
        Self {
            tree,
            key: FIELD_KEY,
            at: None,
        }
    }

    /// A finger on the thumb instead, each position `x` from the screen's left edge.
    fn on_thumb() -> Self {
        Self {
            key: THUMB_KEY,
            ..Self::new()
        }
    }

    /// A frame in which the finger goes through `xs`, going down first if it is up.
    fn moves(&mut self, state: &mut KeyboardState, xs: &[f32]) -> Applied {
        self.frame(state, xs, StrokeEnd::Held)
    }

    /// A frame in which the finger goes through `xs` and lifts on the field.
    fn lifts(&mut self, state: &mut KeyboardState, xs: &[f32]) -> Applied {
        self.frame(state, xs, StrokeEnd::LiftedOn)
    }

    /// A frame in which the finger lifts off the field.
    fn lifts_off(&mut self, state: &mut KeyboardState) -> Applied {
        self.frame(state, &[], StrokeEnd::LiftedOff)
    }

    fn frame(&mut self, state: &mut KeyboardState, xs: &[f32], end: StrokeEnd) -> Applied {
        let path: Vec<f32> = self.at.iter().chain(xs).copied().collect();
        let stroke = Stroke {
            key: self.key.to_owned(),
            ..field_stroke(self.at.is_none(), &path, end)
        };
        self.at = path.last().copied().filter(|_| end == StrokeEnd::Held);
        apply_on(&self.tree, state, stroked(&[stroke]))
    }
}

/// A finger down and up on the field within one frame, at `x`.
fn tap_field(state: &mut KeyboardState, x: f32) -> Applied {
    Finger::new().lifts(state, &[x])
}

fn field_stroke(began: bool, xs: &[f32], end: StrokeEnd) -> Stroke {
    Stroke {
        key: FIELD_KEY.to_owned(),
        bounds: Rect::default(),
        began,
        path: xs.iter().map(|&x| (x, 10.0)).collect(),
        end,
    }
}

fn stroked(strokes: &[Stroke]) -> KeyboardInput<'_> {
    KeyboardInput {
        strokes,
        ..KeyboardInput::default()
    }
}

fn hit_at(x: f32) -> TouchHit {
    TouchHit {
        x,
        y: 10.0,
        width: 100.0,
        height: 100.0,
    }
}

thread_local! {
    static RENDERER: RefCell<ShapingRecorder> = RefCell::new(ShapingRecorder::new(1_280.0, 480.0));
}

fn apply(state: &mut KeyboardState, input: KeyboardInput<'_>) -> Applied {
    apply_on(&keyboard(), state, input)
}

fn apply_on(
    tree: &KeyboardTree<'_>,
    state: &mut KeyboardState,
    input: KeyboardInput<'_>,
) -> Applied {
    RENDERER
        .with_borrow_mut(|renderer| tree.apply(state, input, FRAME_MS, &mut SilentSink, renderer))
}

/// The time each test frame advances.
const FRAME_MS: u32 = 16;

/// How many test frames `ms` takes.
fn frames(ms: u32) -> u32 {
    ms.div_ceil(FRAME_MS)
}

/// Hold the key `id` on `tree` until its alternates bar rises.
fn hold_until_bar(tree: &KeyboardTree<'_>, state: &mut KeyboardState, id: &str) {
    for _ in 0..=frames(LONG_PRESS_MS) {
        apply_on(tree, state, held_on(id, 0.0));
    }
}

/// Where `tree` places the key `id`.
fn placed_rect(tree: &KeyboardTree<'_>, state: &KeyboardState, id: &str) -> FRect {
    let geometry = tree.geometry(state);
    tree.placed_keys(state, &geometry)
        .into_iter()
        .find(|placed| key_id(placed.row, placed.col) == id)
        .expect("BUG: the key is placed on the shown layer")
        .rect
}

/// Half the Deck's size, so scaled to the 0.6 floor.
fn small_keyboard() -> KeyboardTree<'static> {
    KeyboardTree {
        width: 640.0,
        height: 240.0,
        ..keyboard()
    }
}

fn touch_keys(node: &Node, found: &mut Vec<String>) {
    match node {
        Node::Canvas {
            touch_key: Some(key),
            ..
        } => found.push(key.clone()),
        Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
            for child in children {
                touch_keys(child, found);
            }
        }
        Node::Canvas { .. }
        | Node::Paragraph { .. }
        | Node::Button { .. }
        | Node::Spacer { .. }
        | Node::Notification { .. }
        | Node::RelTime { .. }
        | Node::Tag { .. }
        | Node::Switcher { .. }
        | Node::Skeleton(_)
        | Node::Scroll { .. }
        | Node::Modal { .. }
        | Node::ProgressBar { .. }
        | Node::Dimmed { .. } => {}
    }
}

/// Every canvas in `node`, with its touch key, in tree order.
fn canvases<'a>(node: &'a Node, found: &mut Vec<(Option<&'a str>, &'a [Draw])>) {
    match node {
        Node::Canvas {
            touch_key, draws, ..
        } => found.push((touch_key.as_deref(), draws)),
        Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
            for child in children {
                canvases(child, found);
            }
        }
        Node::Paragraph { .. }
        | Node::Button { .. }
        | Node::Spacer { .. }
        | Node::Notification { .. }
        | Node::RelTime { .. }
        | Node::Tag { .. }
        | Node::Switcher { .. }
        | Node::Skeleton(_)
        | Node::Scroll { .. }
        | Node::Modal { .. }
        | Node::ProgressBar { .. }
        | Node::Dimmed { .. } => {}
    }
}

/// The fill `tree` gives the flat key `id`, which its canvas's column carries.
fn key_fill(node: &Node, id: &str) -> Option<Color> {
    match node {
        Node::Column(props, children)
        | Node::Row(props, children)
        | Node::Center(props, children) => {
            let wraps_key = children.iter().any(
                |child| matches!(child, Node::Canvas { touch_key: Some(key), .. } if key == id),
            );
            if wraps_key {
                Some(props.background)
            } else {
                children.iter().find_map(|child| key_fill(child, id))
            }
        }
        Node::Canvas { .. }
        | Node::Paragraph { .. }
        | Node::Button { .. }
        | Node::Spacer { .. }
        | Node::Notification { .. }
        | Node::RelTime { .. }
        | Node::Tag { .. }
        | Node::Switcher { .. }
        | Node::Skeleton(_)
        | Node::Scroll { .. }
        | Node::Modal { .. }
        | Node::ProgressBar { .. }
        | Node::Dimmed { .. } => None,
    }
}

/// The press drawn over the key `id`, each draw as `(from, to, duration)` of its alpha:
/// the animated draws on its canvas past the still, empty one every key ends its rest with.
fn key_alphas(tree: &Node, id: &str) -> Vec<(f32, f32, u32)> {
    let mut found = Vec::new();
    canvases(tree, &mut found);
    let (_, draws) = found
        .into_iter()
        .find(|(key, _)| *key == Some(id))
        .expect("BUG: every key has a canvas");
    draws
        .iter()
        .filter_map(|draw| {
            let Draw::Modified { animations, .. } = draw else {
                return None;
            };
            let AnimationDef {
                property,
                from,
                to,
                duration_ms,
                ..
            } = animations[0];
            assert_eq!(property, AnimProperty::Alpha);
            Some((from, to, duration_ms))
        })
        .skip(1)
        .collect()
}

/// Where a frame of `tree` repaints, as the walk reports it to a frame that keeps its target.
fn damage(tree: &Node) -> Vec<bmc_render::interaction::Rect> {
    let intl = bmc_intl::formatter(bmc_intl::Language::default());
    let mut walk = bmc_render::tree::WalkState::default();
    let mut ctx = walk.context(16, 0, &intl);
    bmc_render::tree::layout_and_render(
        tree,
        keyboard().width,
        keyboard().height,
        &mut ShapingRecorder::new(keyboard().width, keyboard().height),
        &mut bmc_render::FrameTimings::default(),
        &mut ctx,
    )
    .expect("BUG: a keyboard tree lays out and walks")
    .0
    .dynamic_rects
}

/// Whether `rect` lies within `area`, give or take the pixel a damage rect rounds out by.
fn within(rect: &bmc_render::interaction::Rect, area: FRect) -> bool {
    rect.x >= area.x - 1.0
        && rect.y >= area.y - 1.0
        && rect.x + rect.w <= area.x + area.w + 1.0
        && rect.y + rect.h <= area.y + area.h + 1.0
}

/// A draw's alpha held at one, which keeps it dynamic.
const KEPT: (f32, f32, u32) = (1.0, 1.0, 1);

/// The key that decides whether a frame patches the static layer.
fn static_key(tree: &Node) -> bmc_render::partition::StaticBytesKey {
    bmc_render::partition::subtree::host_tree_key(tree)
        .expect("BUG: a keyboard tree keys")
        .static_bytes
}
