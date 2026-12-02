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

use bmc_render::interaction::{Rect, Stroke, StrokeEnd};
use bmc_render::renderer::test_support::ShapingRecorder;
use bmc_render::tree::TouchHit;
use bmc_render::ui::{AnimProperty, AnimationDef, Color, Draw, Node};

use super::{
    Applied, CANCEL_KEY, CONFIRM_KEY, DELETE_ACCELERATE_AT, FIELD_KEY, FIELD_PAD, FRect,
    KEY_REPEAT_INTERVAL_MS, KEY_REPEAT_START_MS, KeyboardIcons, KeyboardInput, KeyboardTree,
    LONG_PRESS_MS, RELEASE_FADE_MS, THUMB_HIDE_MS, THUMB_KEY, key_id, letters_touch_key,
    text_width,
};
use crate::layout::{ALL_LAYOUTS, KeyCode, LayerId};
use crate::sound::SilentSink;
use crate::theme::KeyStyle;
use crate::{EnterBehavior, KeyboardResult, KeyboardState, KeyboardTheme};

fn keyboard() -> KeyboardTree<'static> {
    KeyboardTree {
        layout: ALL_LAYOUTS[0],
        theme: &KeyboardTheme::CARBON_DARK,
        icons: KeyboardIcons::default(),
        width: 1_280.0,
        height: 480.0,
    }
}

fn state() -> KeyboardState {
    KeyboardState::new("", "Wi-Fi password", "Password").with_enter(EnterBehavior::Confirm)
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
    RENDERER.with_borrow_mut(|renderer| tree.apply(state, input, 16, &mut SilentSink, renderer))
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

#[test]
fn every_key_and_the_bar_are_touchable_with_ok_only_beside_a_return_key() {
    let keys: usize = ALL_LAYOUTS[0]
        .active_rows(LayerId::Letters, false)
        .iter()
        .map(|row| row.len())
        .sum();
    let bar_of = |enter: EnterBehavior| {
        let mut found = Vec::new();
        touch_keys(
            &keyboard().build(&state().with_enter(enter), None),
            &mut found,
        );
        let bar: Vec<&str> = [CANCEL_KEY, FIELD_KEY, CONFIRM_KEY]
            .into_iter()
            .filter(|bar| found.iter().any(|key| key == bar))
            .collect();
        (found.len() - keys, bar)
    };

    assert_eq!(
        (
            bar_of(EnterBehavior::Confirm),
            bar_of(EnterBehavior::InsertNewline)
        ),
        (
            (2, vec![CANCEL_KEY, FIELD_KEY]),
            (3, vec![CANCEL_KEY, FIELD_KEY, CONFIRM_KEY]),
        ),
        "the Enter slot confirms, or it is Return and OK sits in the bar"
    );
}

#[test]
fn a_tap_on_a_letter_types_it() {
    let mut state = state();

    let applied = apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('q'))),
    );

    assert!(matches!(applied.result, KeyboardResult::Editing));
    assert_eq!(state.text, "q");
}

#[test]
fn cancel_leaves_the_text_as_it_was() {
    let mut state = KeyboardState::new("secret", "Wi-Fi password", "Password");

    let applied = apply(&mut state, tapped(CANCEL_KEY));

    assert!(matches!(applied.result, KeyboardResult::Cancelled));
    assert_eq!(state.text, "secret");
}

#[test]
fn ok_hands_back_exactly_the_typed_text() {
    let mut state = KeyboardState::new("secret", "Wi-Fi password", "Password")
        .with_enter(EnterBehavior::InsertNewline);

    let result = apply(&mut state, tapped(CONFIRM_KEY)).result;

    assert!(
        matches!(&result, KeyboardResult::Confirmed(text) if text == "secret"),
        "{result:?}"
    );
}

/// The face colour and the texts of the key whose canvas takes `id`'s touches.
fn key_face(node: &Node, id: &str) -> Option<(Color, Vec<String>)> {
    let (Node::Column(props, children)
    | Node::Row(props, children)
    | Node::Center(props, children)) = node
    else {
        return None;
    };
    let texts = children.iter().find_map(|child| {
        let Node::Canvas {
            touch_key: Some(key),
            draws,
            ..
        } = child
        else {
            return None;
        };
        (key == id).then(|| {
            draws
                .iter()
                .filter_map(|draw| {
                    if let Draw::Text { text, .. } = draw {
                        Some(text.clone())
                    } else {
                        None
                    }
                })
                .collect()
        })
    });
    texts
        .map(|texts| (props.background, texts))
        .or_else(|| children.iter().find_map(|child| key_face(child, id)))
}

#[test]
fn the_enter_slot_is_the_confirm_key_worded_by_the_screen() {
    let enter = id_of(|code| code == KeyCode::Enter);
    let face_of = |enter_behavior: EnterBehavior| {
        let state = state()
            .with_enter(enter_behavior)
            .with_confirm_label("Connect");
        key_face(&keyboard().build(&state, None), &enter).expect("BUG: the layout has Enter")
    };
    let KeyStyle::Flat { bg: confirm_bg, .. } = KeyboardTheme::CARBON_DARK.confirm else {
        panic!("BUG: the dark theme's confirm style is flat");
    };

    let as_return = face_of(EnterBehavior::InsertNewline).1;
    assert_eq!(
        (
            face_of(EnterBehavior::Confirm),
            as_return.iter().any(|text| text == "Connect")
        ),
        ((confirm_bg, vec!["Connect".to_owned()]), false),
        "confirming, the slot wears OK's colour and the screen's word, as Return neither: \
         {as_return:?}"
    );
}

#[test]
fn the_field_runs_to_the_bar_end_unless_ok_sits_there() {
    let gap_after_field = |enter: EnterBehavior| {
        let mut state = state().with_enter(enter);
        // The first frame measures the bar's labels, which size OK.
        apply(&mut state, KeyboardInput::default());
        let geometry = keyboard().geometry(&state);
        (geometry.bar.x + geometry.bar.w) - (geometry.field.x + geometry.field.w)
    };
    let (confirming, returning) = (
        gap_after_field(EnterBehavior::Confirm),
        gap_after_field(EnterBehavior::InsertNewline),
    );

    assert!(
        confirming.abs() < 0.01 && returning > 0.0,
        "the field takes OK's place when the Enter slot confirms: \
         {confirming} px left over, {returning} px with OK"
    );
}

#[test]
fn rewording_ok_resizes_it() {
    let mut state = state().with_enter(EnterBehavior::InsertNewline);
    apply(&mut state, KeyboardInput::default());
    let short = keyboard().geometry(&state).confirm_w;
    state.confirm_label = "Connect to Wi-Fi".to_owned();
    apply(&mut state, KeyboardInput::default());
    let long = keyboard().geometry(&state).confirm_w;

    assert!(
        long > short,
        "OK is as wide as its label, however often it is reworded: {short} then {long}"
    );
}

#[test]
fn a_long_cancel_label_widens_its_button() {
    let mut state = state();
    apply(&mut state, KeyboardInput::default());
    let short = keyboard().geometry(&state).cancel_w;
    state.cancel_label = "Zrušit zadávání".to_owned();
    apply(&mut state, KeyboardInput::default());
    let long = keyboard().geometry(&state).cancel_w;

    assert!(
        long > short,
        "Cancel is as wide as the label the host gave it: {short} then {long}"
    );
}

#[test]
fn enter_confirms_when_the_screen_asks_it_to() {
    let mut state = state();
    apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('a'))),
    );

    let result = apply(&mut state, tapped(&id_of(|code| code == KeyCode::Enter))).result;

    assert!(
        matches!(&result, KeyboardResult::Confirmed(text) if text == "a"),
        "{result:?}"
    );
}

/// The keys on the letters layer
/// with alternates, and those alternates.
fn keys_with_alternates() -> Vec<(String, &'static str)> {
    let rows = ALL_LAYOUTS[0].active_rows(LayerId::Letters, false);
    (0_u8..)
        .zip(rows.iter())
        .flat_map(|(row, keys)| {
            (0_u8..)
                .zip(keys.iter())
                .filter(|(_, key)| !key.popup.is_empty())
                .map(move |(col, key)| (key_id(row, col), key.popup))
        })
        .collect()
}

/// The first key on the letters layer
/// with alternates, and those alternates.
fn key_with_alternates() -> (String, &'static str) {
    keys_with_alternates()
        .into_iter()
        .next()
        .expect("BUG: some key on the letters layer has alternates")
}

#[test]
fn holding_a_key_offers_its_alternates_and_a_slide_picks_one() {
    let mut state = state();
    let (id, popup) = key_with_alternates();
    let first = popup.chars().next().expect("BUG: a non-empty popup");

    // The press starts the wait, then the hold
    // runs past the threshold frame by frame.
    apply(&mut state, held_on(&id, 0.0));
    for _ in 0..LONG_PRESS_MS.div_ceil(16) {
        apply(&mut state, held_on(&id, 0.0));
    }
    assert!(
        matches!(state.long_press, super::LongPressState::Active { .. }),
        "a hold past the threshold raises the bar"
    );

    // Slide onto the bar's first cell:
    // the finger is placed relative to the held key.
    let super::LongPressState::Active { bar, cell_w, .. } = state.long_press else {
        unreachable!("checked active above")
    };
    let geometry = keyboard().geometry(&state);
    let held_x = keyboard()
        .placed_keys(&state, &geometry)
        .into_iter()
        .find(|placed| key_id(placed.row, placed.col) == id)
        .expect("BUG: the held key is placed")
        .rect
        .x;
    apply(
        &mut state,
        held_on(
            &id,
            bar.x + cell_w * super::POPUP_PAD_RATIO + cell_w / 2.0 - held_x,
        ),
    );

    // The release types the alternate under the finger, not the key itself.
    let released = apply(&mut state, KeyboardInput::default());
    assert_eq!(state.text, first.to_string());
    assert!(
        released.redraw,
        "the frame on screen still shows the bar, so a replay would leave it up"
    );
}

#[test]
fn a_held_key_waits_for_its_long_press_without_rebuilding() {
    let mut state = state();
    let (id, _) = key_with_alternates();
    apply(&mut state, held_on(&id, 0.0));

    assert_eq!(
        (
            KeyboardTree::needs_rebuild(&state),
            KeyboardTree::long_press_due_in_ms(&state),
        ),
        (false, Some(LONG_PRESS_MS)),
        "the held key draws nothing new until its bar is due"
    );
}

#[test]
fn a_finger_slid_onto_another_key_waits_for_that_ones_long_press() {
    let keys = keys_with_alternates();
    let [(first, _), (second, _), ..] = keys.as_slice() else {
        panic!("BUG: the letters layer has two keys with alternates");
    };
    let mut state = state();
    apply(&mut state, held_on(first, 0.0));
    apply(&mut state, held_on(first, 0.0));
    apply(&mut state, held_on(second, 0.0));

    assert_eq!(
        KeyboardTree::long_press_due_in_ms(&state),
        Some(LONG_PRESS_MS),
        "the wait starts over on the key under the finger, with no frame left to start it"
    );
}

#[test]
fn a_held_key_draws_its_press_kept_still() {
    let id = id_of(|code| code == KeyCode::Char('q'));
    let alphas = key_alphas(&keyboard().build(&state(), Some(&id)), &id);

    assert!(
        !alphas.is_empty() && alphas.iter().all(|&alpha| alpha == KEPT),
        "the pressed face and label, held at full alpha: {alphas:?}"
    );
}

#[test]
fn a_released_key_fades_as_a_tree_animation_the_frames_replay() {
    let mut state = state();
    let id = id_of(|code| code == KeyCode::Char('q'));
    apply(&mut state, tapped(&id));
    let alphas = key_alphas(&keyboard().build(&state, None), &id);

    assert!(
        !alphas.is_empty()
            && alphas
                .iter()
                .all(|&alpha| alpha == (1.0, 0.0, RELEASE_FADE_MS)),
        "the pressed face and label fade out: {alphas:?}"
    );
    assert!(
        !KeyboardTree::needs_rebuild(&state),
        "the animation, not a rebuild, carries the fade"
    );
}

#[test]
fn a_rebuild_after_the_fade_draws_the_key_at_rest() {
    let mut state = state();
    let id = id_of(|code| code == KeyCode::Char('q'));
    apply(&mut state, tapped(&id));
    for _ in 0..RELEASE_FADE_MS.div_ceil(16) {
        apply(&mut state, KeyboardInput::default());
    }

    assert_eq!(key_alphas(&keyboard().build(&state, None), &id), []);
}

#[test]
fn a_frame_repaints_only_the_text_field_and_the_lit_key() {
    let mut state = state();
    apply(&mut state, KeyboardInput::default());
    let id = id_of(|code| code == KeyCode::Char('q'));
    let geometry = keyboard().geometry(&state);
    let key = keyboard()
        .placed_keys(&state, &geometry)
        .into_iter()
        .find(|placed| key_id(placed.row, placed.col) == id)
        .expect("BUG: q is on the letters layer")
        .rect;
    let at_rest = damage(&keyboard().build(&state, None));
    let held = damage(&keyboard().build(&state, Some(&id)));

    assert!(
        at_rest.iter().all(|rect| within(rect, geometry.field)),
        "at rest only the cursor repaints: {at_rest:?}"
    );
    assert!(
        held.iter().any(|rect| within(rect, key))
            && held
                .iter()
                .all(|rect| within(rect, key) || within(rect, geometry.field)),
        "a press repaints its key and nothing else: {held:?}"
    );
}

#[test]
fn a_press_and_its_fade_leave_the_static_layer_as_it_was() {
    let mut state = state();
    let id = id_of(|code| code == KeyCode::Char('q'));
    let at_rest = static_key(&keyboard().build(&state, None));
    let held = static_key(&keyboard().build(&state, Some(&id)));

    apply(&mut state, tapped(&id));
    let fading = static_key(&keyboard().build(&state, None));
    for _ in 0..RELEASE_FADE_MS.div_ceil(16) {
        apply(&mut state, KeyboardInput::default());
    }
    let settled = static_key(&keyboard().build(&state, None));

    assert_eq!(
        (held == at_rest, fading == settled),
        (true, true),
        "only dynamic draws follow the finger, so no press patches the layer"
    );
}

#[test]
fn the_cursor_blinks_and_typing_shows_it_again() {
    let mut state = state();
    let mut flipped = false;
    for _ in 0..crate::CURSOR_BLINK_MS.div_ceil(16) {
        flipped |= apply(&mut state, KeyboardInput::default()).redraw;
    }
    let hidden = !state.cursor_shown();
    apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('q'))),
    );

    assert_eq!(
        (hidden, flipped, state.cursor_shown()),
        (true, true, true),
        "it hides after a blink, rebuilds the frame that hides it, and shows on a keystroke"
    );
}

/// Where the cursor shows in the field,
/// from the start of the text it can show.
fn cursor_in_view(state: &KeyboardState) -> f32 {
    state.field.cursor_x - state.field.scroll
}

fn type_text(state: &mut KeyboardState, text: &str) {
    for ch in text.chars() {
        state.insert_char(ch);
        apply(state, KeyboardInput::default());
    }
}

#[test]
fn typing_past_the_field_keeps_the_cursor_in_view() {
    let mut state = state();
    type_text(&mut state, &"correct horse battery staple ".repeat(4));
    let view_w = keyboard().geometry(&state).field_view_w();

    assert!(
        state.field.scroll > 0.0 && (0.0..=view_w).contains(&cursor_in_view(&state)),
        "the text scrolls so the cursor stays in the field: {:?}, view {view_w}",
        state.field
    );
}

#[test]
fn erasing_scrolls_the_text_back_without_a_gap_after_it() {
    let mut state = state();
    type_text(&mut state, &"correct horse battery staple ".repeat(4));
    while state.text != "correct horse" {
        state.backspace();
        apply(&mut state, KeyboardInput::default());
    }

    assert_eq!(
        state.field.scroll, 0.0,
        "a text that fits the field again is not scrolled"
    );
}

#[test]
fn moving_the_cursor_back_scrolls_the_text_to_keep_it_in_view() {
    let mut state = state();
    type_text(&mut state, &"correct horse battery staple ".repeat(4));
    let view_w = keyboard().geometry(&state).field_view_w();
    let mut out_of_view = Vec::new();
    while state.cursor_left() {
        apply(&mut state, KeyboardInput::default());
        if !(0.0..=view_w).contains(&cursor_in_view(&state)) {
            out_of_view.push(state.cursor);
        }
    }

    assert_eq!(
        (out_of_view, state.field.scroll),
        (Vec::new(), 0.0),
        "every step back keeps the cursor in the field, and the start shows the text's start"
    );
}

/// Where along the field `prefix` ends,
/// at the keyboard's reference size.
fn field_x_after(prefix: &str) -> f32 {
    let size = keyboard().geometry(&state()).font_size;
    FIELD_PAD + RENDERER.with_borrow_mut(|renderer| text_width(renderer, prefix, size))
}

fn long_text() -> KeyboardState {
    let mut state = state();
    type_text(&mut state, &"correct horse battery staple ".repeat(4));
    state
}

#[test]
fn a_tap_on_the_field_puts_the_cursor_at_the_nearest_boundary() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    let mut placed = Vec::new();
    for x in [
        0.0,
        field_x_after("correct") + 1.0,
        field_x_after("correct h") - 1.0,
        field_x_after("correct horse") + 100.0,
    ] {
        tap_field(&mut state, x);
        placed.push(state.cursor);
    }

    assert_eq!(
        placed,
        [0, "correct".len(), "correct h".len(), "correct horse".len()],
        "the start, either side of a boundary, and past the text's end"
    );
}

#[test]
fn a_tap_on_the_field_redraws_with_the_cursor_where_it_landed() {
    let mut state = long_text();
    let redraw = tap_field(&mut state, 600.0).redraw;
    let before = state
        .text
        .get(..state.cursor)
        .expect("BUG: the cursor sits on a char boundary");

    assert!(
        redraw && (state.field.cursor_x - (field_x_after(before) - FIELD_PAD)).abs() < 0.01,
        "the tap's own frame draws the cursor where it put it: \
         redraw {redraw}, cursor_x {} for {before:?}",
        state.field.cursor_x
    );
}

#[test]
fn a_tap_on_the_field_shows_the_cursor_again() {
    let mut state = long_text();
    for _ in 0..crate::CURSOR_BLINK_MS.div_ceil(16) {
        apply(&mut state, KeyboardInput::default());
    }
    let hidden = !state.cursor_shown();
    tap_field(&mut state, 600.0);

    assert_eq!(
        (hidden, state.cursor_shown()),
        (true, true),
        "a tap shows the cursor where it put it, whatever the blink was doing"
    );
}

#[test]
fn a_tap_lands_on_a_char_boundary_in_multi_byte_text() {
    let mut state = state();
    type_text(&mut state, "café crème");
    tap_field(&mut state, field_x_after("café") - 1.0);

    assert_eq!(
        state.cursor,
        "café".len(),
        "a tap on the é's right half lands after it, not inside it"
    );
}

#[test]
fn a_pan_moves_the_text_and_its_lift_leaves_the_cursor() {
    let mut state = long_text();
    let scrolled = state.field.scroll;
    let mut finger = Finger::new();
    for x in [600.0, 650.0, 700.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);

    let (scroll, cursor) = (state.field.scroll, state.cursor);
    assert!(
        (scroll - (scrolled - 100.0)).abs() < 0.01 && cursor == state.text.len(),
        "the text follows the finger 100 px from {scrolled}, at {scroll}, \
         and the cursor stays at the end, at {cursor} of {}",
        state.text.len()
    );
}

#[test]
fn a_flick_within_one_frame_pans_the_whole_way_and_places_no_cursor() {
    let mut state = long_text();
    // Long enough to pan twice and still not reach the text's start.
    type_text(&mut state, &"correct horse battery staple ".repeat(2));
    let mut panning = Finger::new();
    panning.moves(&mut state, &[600.0, 700.0]);
    panning.lifts(&mut state, &[]);
    let scrolled = state.field.scroll;
    Finger::new().lifts(&mut state, &[600.0, 700.0]);

    let (scroll, cursor) = (state.field.scroll, state.cursor);
    assert!(
        (scroll - (scrolled - 100.0)).abs() < 0.01 && cursor == state.text.len(),
        "the text follows the finger from where it went down to where it lifted, \
         {scrolled} to {scroll}, and the cursor stays at the end, at {cursor} of {}",
        state.text.len()
    );
}

#[test]
fn a_lift_and_a_new_press_in_one_frame_stay_apart() {
    let mut state = long_text();
    Finger::new().moves(&mut state, &[600.0, 700.0]);
    let panned = state.field.scroll;
    apply(
        &mut state,
        stroked(&[
            field_stroke(false, &[700.0], StrokeEnd::LiftedOn),
            field_stroke(true, &[400.0], StrokeEnd::Held),
        ]),
    );
    apply(
        &mut state,
        stroked(&[field_stroke(false, &[400.0], StrokeEnd::LiftedOn)]),
    );

    assert!(
        (state.field.scroll - panned).abs() < 0.01 && state.cursor < state.text.len(),
        "the new press neither carries the pan on nor loses its tap: \
         scroll {} from {panned}, cursor {} of {}",
        state.field.scroll,
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_press_whose_pan_ended_unseen_starts_afresh() {
    let mut state = long_text();
    Finger::new().moves(&mut state, &[600.0, 700.0]);
    apply(
        &mut state,
        stroked(&[field_stroke(true, &[400.0], StrokeEnd::Held)]),
    );
    apply(
        &mut state,
        stroked(&[field_stroke(false, &[400.0], StrokeEnd::LiftedOn)]),
    );

    assert!(
        state.cursor < state.text.len(),
        "a cancelled touch's lift never arrives, and the next press is a tap of its own: \
         cursor {} of {}",
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_pan_back_to_where_it_began_still_places_no_cursor() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 500.0, 598.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);

    assert_eq!(
        state.cursor,
        state.text.len(),
        "once past the slop it stays a pan, however close to its start it lifts"
    );
}

#[test]
fn a_pan_lifted_off_the_field_leaves_the_next_tap_free() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 700.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts_off(&mut state);
    tap_field(&mut state, 600.0);

    assert!(
        state.cursor < state.text.len(),
        "a pan that lifted off the field must not swallow the next tap, cursor {} of {}",
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_press_right_after_a_pan_lifted_on_the_field_starts_afresh() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 700.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);
    finger.moves(&mut state, &[400.0]);
    finger.lifts(&mut state, &[]);

    assert!(
        state.cursor < state.text.len(),
        "the pan's lift ends it, so the next press is a tap, cursor {} of {}",
        state.cursor,
        state.text.len()
    );
}

#[test]
fn the_slop_shrinks_with_a_smaller_keyboard() {
    let mut finger = Finger::on(small_keyboard());
    let mut state = long_text();
    let mut scrolls = Vec::new();
    for x in [300.0, 306.0] {
        finger.moves(&mut state, &[x]);
        scrolls.push(state.field.scroll);
    }

    assert!(
        scrolls[1] < scrolls[0],
        "6 px is past the slop at the 0.6 scale floor, so the text pans: {scrolls:?}"
    );
}

#[test]
fn a_tap_on_a_smaller_keyboard_lands_where_it_is_drawn() {
    let small = small_keyboard();
    let mut state = state();
    type_text(&mut state, "correct horse");
    let geometry = small.geometry(&state);
    let x_after = |prefix: &str| {
        geometry.scale.px(FIELD_PAD)
            + RENDERER.with_borrow_mut(|renderer| text_width(renderer, prefix, geometry.font_size))
    };
    let h_middle = f32::midpoint(x_after("correct "), x_after("correct h"));
    Finger::on(small).lifts(&mut state, &[h_middle + 2.0]);

    assert_eq!(
        state.cursor,
        "correct h".len(),
        "a tap just right of the h's middle lands after it"
    );
}

#[test]
fn a_wobble_within_the_slop_still_places_the_cursor() {
    let mut state = long_text();
    let scrolled = state.field.scroll;
    assert!(
        scrolled > 0.0,
        "the text overflows the field, so it shows its end"
    );
    let before_last_word = state
        .text
        .strip_suffix("staple ")
        .expect("BUG: the long text ends in its phrase's last word")
        .to_owned();
    let x = field_x_after(&before_last_word) - scrolled + 1.0;
    let mut finger = Finger::new();
    finger.moves(&mut state, &[x - 4.0]);
    finger.moves(&mut state, &[x]);
    finger.lifts(&mut state, &[]);

    assert_eq!(
        (state.field.scroll, state.cursor),
        (scrolled, before_last_word.len()),
        "no pan, and the cursor goes where the finger lifted on the scrolled text"
    );
}

#[test]
fn a_finger_redraws_only_once_it_pans() {
    let mut state = long_text();
    let mut finger = Finger::new();
    let redraws = [
        finger.moves(&mut state, &[600.0]).redraw,
        finger.moves(&mut state, &[604.0]).redraw,
        finger.moves(&mut state, &[620.0]).redraw,
    ];

    assert_eq!(
        redraws,
        [false, false, true],
        "neither the landing nor the wobble changes what the field shows, the pan does"
    );
}

#[test]
fn a_pan_stops_at_either_end_of_the_text() {
    let mut state = long_text();
    let max_scroll = state.field.text_w - keyboard().geometry(&state).field_view_w();
    let mut finger = Finger::new();
    finger.moves(&mut state, &[600.0, 5_000.0]);
    let at_start = state.field.scroll;
    finger.moves(&mut state, &[-5_000.0]);

    assert_eq!(
        (at_start, state.field.scroll),
        (0.0, max_scroll),
        "dragged right it shows the text's start, dragged left its end"
    );
}

#[test]
fn a_pan_on_text_shorter_than_the_field_stays_put() {
    let mut state = state();
    type_text(&mut state, "ab");
    Finger::new().moves(&mut state, &[600.0, 700.0]);

    assert_eq!(
        state.field.scroll, 0.0,
        "a text the field holds whole has nowhere to pan"
    );
}

#[test]
fn a_lift_that_first_crosses_the_slop_places_no_cursor() {
    let mut state = long_text();
    let mut finger = Finger::new();
    for x in [600.0, 606.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[612.0]);

    assert_eq!(
        state.cursor,
        state.text.len(),
        "a lift past the slop from where the drag began is a pan, \
         even when no held frame saw it get there"
    );
}

#[test]
fn a_slow_pan_in_steps_under_the_slop_still_pans() {
    let mut state = long_text();
    let scrolled = state.field.scroll;
    let mut finger = Finger::new();
    for x in [600.0, 605.0, 610.0, 615.0] {
        finger.moves(&mut state, &[x]);
    }
    finger.lifts(&mut state, &[]);

    assert!(
        state.field.scroll < scrolled && state.cursor == state.text.len(),
        "the slop counts from where the drag began, not the last frame: \
         scroll {} from {scrolled}, cursor {} of {}",
        state.field.scroll,
        state.cursor,
        state.text.len()
    );
}

#[test]
fn a_pan_reaches_the_text_end_with_the_cursor_at_its_start() {
    let mut state = long_text();
    state.place_cursor(0);
    apply(&mut state, KeyboardInput::default());
    let max_scroll =
        field_x_after(&state.text) - FIELD_PAD - keyboard().geometry(&state).field_view_w();
    Finger::new().moves(&mut state, &[600.0, -5_000.0]);

    assert!(
        (state.field.scroll - max_scroll).abs() < 0.01,
        "the pan goes as far as the text, not the cursor: scroll {} of {max_scroll}",
        state.field.scroll
    );
}

fn thumb_drawn(state: &KeyboardState) -> bool {
    let mut found = Vec::new();
    touch_keys(&keyboard().build(state, None), &mut found);
    found.iter().any(|key| key == THUMB_KEY)
}

#[test]
fn a_tap_on_the_field_shows_the_thumb_and_a_pan_does_not() {
    let mut tapped = long_text();
    tap_field(&mut tapped, 600.0);
    let mut panned = long_text();
    let mut finger = Finger::new();
    finger.moves(&mut panned, &[600.0, 700.0]);
    finger.lifts(&mut panned, &[]);

    assert_eq!(
        (thumb_drawn(&tapped), thumb_drawn(&panned)),
        (true, false),
        "only a tap that places the cursor puts the thumb under it"
    );
}

#[test]
fn the_thumb_hides_once_left_alone_for_the_delay() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    for _ in 1..THUMB_HIDE_MS.div_ceil(16) {
        apply(&mut state, KeyboardInput::default());
    }
    let shown_just_before = state.thumb.is_some();
    let hiding = apply(&mut state, KeyboardInput::default());

    assert_eq!(
        (shown_just_before, state.thumb.is_some(), hiding.redraw),
        (true, false, true),
        "it stays until the delay is up, and the frame it hides in is drawn again"
    );
}

#[test]
fn typing_hides_the_thumb() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    apply(
        &mut state,
        tapped(&id_of(|code| code == KeyCode::Char('q'))),
    );

    assert!(
        state.thumb.is_none(),
        "the thumb goes once something is typed"
    );
}

#[test]
fn a_thumb_held_still_does_not_hide() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    let mut finger = Finger::on_thumb();
    finger.moves(&mut state, &[500.0]);
    for _ in 0..THUMB_HIDE_MS.div_ceil(16) + 10 {
        finger.moves(&mut state, &[]);
    }

    assert!(
        state.thumb.is_some(),
        "the delay counts only once the finger lets go"
    );
}

/// A frame of a finger on the thumb, its region at `left`
/// on screen and the finger through `xs`, also on screen.
fn thumb_frame(
    state: &mut KeyboardState,
    left: f32,
    began: bool,
    xs: &[f32],
    end: StrokeEnd,
) -> Applied {
    let stroke = Stroke {
        key: THUMB_KEY.to_owned(),
        bounds: Rect {
            x: left,
            ..Rect::default()
        },
        path: xs.iter().map(|&x| (x - left, 10.0)).collect(),
        ..field_stroke(began, &[], end)
    };
    apply(state, stroked(&[stroke]))
}

#[test]
fn dragging_the_thumb_moves_the_cursor_as_far_as_the_finger() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    tap_field(&mut state, field_x_after("correct") + 1.0);
    let placed = state.cursor;
    let travel = field_x_after("correct h") - field_x_after("correct");
    thumb_frame(&mut state, 480.0, true, &[500.0], StrokeEnd::Held);
    // The thumb has moved on with the cursor, under the finger.
    thumb_frame(
        &mut state,
        480.0 + travel,
        false,
        &[500.0, 500.0 + travel],
        StrokeEnd::LiftedOn,
    );

    assert_eq!(
        (placed, state.cursor),
        ("correct".len(), "correct h".len()),
        "the cursor goes as far through the text as the finger went on screen"
    );
}

#[test]
fn a_slow_thumb_drag_adds_up_from_where_it_began() {
    let mut state = state();
    type_text(&mut state, "correct horse");
    tap_field(&mut state, field_x_after("correct ") + 1.0);
    let step = 0.4 * (field_x_after("correct h") - field_x_after("correct "));
    let mut finger = Finger::on_thumb();
    for i in 0..4_u8 {
        finger.moves(&mut state, &[500.0 + f32::from(i) * step]);
    }
    finger.lifts(&mut state, &[]);

    assert_eq!(
        state.cursor,
        "correct h".len(),
        "steps under half a letter each still carry the cursor over the h together"
    );
}

#[test]
fn dragging_the_thumb_past_the_field_edge_scrolls_the_cursor_into_view() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    let placed = state.cursor;
    Finger::on_thumb().moves(&mut state, &[500.0, -5_000.0]);

    assert!(
        placed > 0 && state.cursor == 0 && state.field.scroll.abs() < 0.01,
        "past the left edge the cursor reaches the text's start and the field shows it: \
         cursor {placed} to {}, scroll {}",
        state.cursor,
        state.field.scroll
    );
}

#[test]
fn a_host_waiting_for_the_next_change_wakes_for_the_thumb_to_hide() {
    let mut state = long_text();
    tap_field(&mut state, 600.0);
    RENDERER.with_borrow_mut(|renderer| {
        keyboard().apply(
            &mut state,
            KeyboardInput::default(),
            THUMB_HIDE_MS - 10,
            &mut SilentSink,
            renderer,
        )
    });

    assert_eq!(
        KeyboardTree::next_change_in_ms(&state),
        10,
        "the thumb hides sooner than the cursor next blinks"
    );
}

/// A frame `delta_ms` long with a finger held on `id`.
fn held_for(state: &mut KeyboardState, id: &str, delta_ms: u32) -> Applied {
    RENDERER.with_borrow_mut(|renderer| {
        keyboard().apply(
            state,
            held_on(id, 10.0),
            delta_ms,
            &mut SilentSink,
            renderer,
        )
    })
}

/// Hold `id` for `ms` more, 16 ms
/// at a time, as a host frames a held key.
fn held_through(state: &mut KeyboardState, id: &str, ms: u32) {
    let mut left = ms;
    while left > 0 {
        let step = left.min(16);
        held_for(state, id, step);
        left -= step;
    }
}

fn backspace_key() -> String {
    id_of(|code| code == KeyCode::Backspace)
}

/// Text long enough that a held Backspace or arrow never runs out of it.
fn sixty_letters() -> KeyboardState {
    let mut state = state();
    type_text(&mut state, &"abcdefghij".repeat(6));
    state
}

#[test]
fn a_held_backspace_repeats_after_the_start_delay_then_at_the_interval() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    let mut deleted = Vec::new();
    for delta in [KEY_REPEAT_START_MS - 1, 1, 2 * KEY_REPEAT_INTERVAL_MS] {
        held_for(&mut state, &key, delta);
        deleted.push(60 - state.text.len());
    }

    assert_eq!(
        deleted,
        [0, 1, 3],
        "none before the delay, one at it, and both repeats a long frame spans"
    );
}

#[test]
fn releasing_a_key_that_repeated_types_nothing_more() {
    let mut quick = sixty_letters();
    let mut held = sixty_letters();
    let key = backspace_key();
    held_for(&mut quick, &key, 16);
    held_for(&mut quick, &key, 100);
    apply(&mut quick, tapped(&key));
    held_for(&mut held, &key, 16);
    held_for(&mut held, &key, KEY_REPEAT_START_MS);
    apply(&mut held, tapped(&key));

    assert_eq!(
        (60 - quick.text.len(), 60 - held.text.len()),
        (1, 1),
        "a quick tap deletes on its release, a hold that repeated already has"
    );
}

#[test]
fn a_long_held_backspace_deletes_two_at_a_time() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    let repeats = DELETE_ACCELERATE_AT + 5;
    held_through(
        &mut state,
        &key,
        KEY_REPEAT_START_MS + (repeats - 1) * KEY_REPEAT_INTERVAL_MS,
    );

    assert_eq!(
        60 - state.text.len(),
        usize::try_from(DELETE_ACCELERATE_AT + 2 * 5).expect("BUG: a few dozen fits"),
        "one each for the first {DELETE_ACCELERATE_AT} repeats, two each after"
    );
}

#[test]
fn a_frame_after_a_stall_catches_up_only_a_few_repeats() {
    let mut state = sixty_letters();
    let key = id_of(|code| code == KeyCode::CursorLeft);
    held_for(&mut state, &key, 16);
    held_for(&mut state, &key, KEY_REPEAT_START_MS);
    let before = state.cursor;

    held_for(&mut state, &key, 5_000);

    assert_eq!(
        before - state.cursor,
        usize::try_from(super::MAX_REPEATS_PER_FRAME).expect("BUG: a handful fits"),
        "the stall's other repeats are dropped, not replayed"
    );
}

#[test]
fn a_held_arrow_repeats_one_step_at_a_time() {
    let mut state = sixty_letters();
    let key = id_of(|code| code == KeyCode::CursorLeft);
    held_for(&mut state, &key, 16);
    let repeats = DELETE_ACCELERATE_AT + 5;
    held_through(
        &mut state,
        &key,
        KEY_REPEAT_START_MS + (repeats - 1) * KEY_REPEAT_INTERVAL_MS,
    );

    assert_eq!(
        60 - state.cursor,
        usize::try_from(repeats).expect("BUG: a few dozen fits"),
        "an arrow steps one character a repeat, however long it is held"
    );
}

#[test]
fn a_held_letter_does_not_repeat() {
    let mut state = sixty_letters();
    let key = id_of(|code| code == KeyCode::Char('q'));
    held_for(&mut state, &key, 16);
    held_for(&mut state, &key, 2_000);

    assert_eq!(
        state.text.len(),
        60,
        "a letter opens its alternates instead"
    );
}

#[test]
fn a_host_waiting_for_the_next_change_wakes_for_the_next_repeat() {
    let mut state = sixty_letters();
    let key = backspace_key();
    held_for(&mut state, &key, 16);
    held_for(&mut state, &key, KEY_REPEAT_START_MS + 20);

    assert_eq!(
        KeyboardTree::next_change_in_ms(&state),
        KEY_REPEAT_INTERVAL_MS - 20,
        "the next repeat comes before the cursor next blinks"
    );
}

#[test]
fn a_trailing_space_moves_the_cursor_on() {
    let mut state = state();
    type_text(&mut state, "abc");
    let after_letters = state.field.cursor_x;
    type_text(&mut state, " ");

    assert!(
        state.field.cursor_x > after_letters,
        "the field measures the space at the text's end too: {after_letters} then {}",
        state.field.cursor_x
    );
}
