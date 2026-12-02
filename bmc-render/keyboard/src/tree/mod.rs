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

//! The keyboard as a node tree, one node per key,
//! so a tree that diffs its frames can leave the keys
//! that did not change alone.
//!
//! The host owns the tree and feeds it the touches.
//! Each frame it resolves them against the keys on screen, hands them to [`KeyboardTree::apply`],
//! and only then renders [`KeyboardTree::build`],
//! so that frame already shows what they did.

use bmc_render::interaction::{Stroke, StrokeEnd};
use bmc_render::renderer::Renderer;
use bmc_render::tree::TouchHit;
use bmc_render::ui::{
    AnimProperty, Color, CrossAlign, Draw, Easing, LoopMode, Node, PropsData, Span, SvgId,
    TextAlign, TextOverflow, TextStyle,
};

use crate::icons;
use crate::layout::{Key, KeyCode, KeyboardLayout, LayerId};
use crate::sound::AudioSink;
use crate::theme::{KeyStyle, resolve_key_style};
use crate::{EnterBehavior, KeyboardResult, KeyboardState, KeyboardTheme, Press};

const CANCEL_KEY: &str = "kb::cancel";
const CONFIRM_KEY: &str = "kb::confirm";
const FIELD_KEY: &str = "kb::field";
const THUMB_KEY: &str = "kb::thumb";

/// How long the thumb stays once no finger is on it or the field,
/// as Android's insertion handle does (`DELAY_BEFORE_HANDLE_FADES_OUT`).
pub(crate) const THUMB_HIDE_MS: u32 = 4_000;

/// How far a finger on the field may move, at [`REFERENCE_HEIGHT`],
/// and still place the cursor rather than pan.
///
/// Measured along the field only, since it scrolls only sideways.
const TAP_SLOP: f32 = 8.0;

/// How long Backspace or an arrow is held before it repeats,
/// and how often it does then, as Android's keyboard does
/// (`config_key_repeat_start_timeout`, `config_key_repeat_interval`).
pub(crate) const KEY_REPEAT_START_MS: u32 = 400;
pub(crate) const KEY_REPEAT_INTERVAL_MS: u32 = 50;

/// Repeats of Backspace after which each one deletes two characters,
/// as Android's keyboard does (`DELETE_ACCELERATE_AT`).
pub(crate) const DELETE_ACCELERATE_AT: u32 = 20;

/// The most repeats one frame catches up on: 200 ms of them,
/// well past the slowest frame a full repaint takes.
///
/// A frame later than that drops the rest, as Android's
/// keyboard goes on from a stall rather than replaying it.
pub(crate) const MAX_REPEATS_PER_FRAME: u32 = 4;

/// How long a released key's highlight takes to fade out.
const RELEASE_FADE_MS: u32 = 150;

/// How long a key is held before its alternates pop up.
pub(crate) const LONG_PRESS_MS: u32 = 300;

/// Inner padding of the popup bar, as a fraction of a cell's width.
pub(crate) const POPUP_PAD_RATIO: f32 = 0.10;

/// The height every size is authored for, scaled to the one the keyboard gets.
const REFERENCE_HEIGHT: f32 = 480.0;

// The bar's sizes at `REFERENCE_HEIGHT`,
// which lay it out and size its field alike.
const TITLE_H: f32 = 36.0;
const FIELD_H: f32 = 56.0;
const FIELD_FONT: f32 = 26.0;
const FIELD_PAD: f32 = 8.0;
const CURSOR_W: f32 = 3.0;
const THUMB_W: f32 = 39.0;
/// Straight segments the thumb's round part is drawn with.
const THUMB_ARC_STEPS: u8 = 32;
const BUTTON_FONT: f32 = 20.0;
const BUTTON_PAD: f32 = 16.0;
const BAR_GAP: f32 = 4.0;

/// What the bar needs measured through the renderer, which `build`
/// has no access to, so [`KeyboardTree::apply`] keeps it here.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FieldView {
    // The field's font size the rest was measured at, 0 before the first measure.
    font_size: f32,
    // The labels their widths were measured for,
    // since a screen may reword them.
    cancel_label: String,
    cancel_label_w: f32,
    confirm_label: String,
    confirm_label_w: f32,
    // The text before the cursor, the text's length and the field's view,
    // as they were when `cursor_x` and `text_w` were last measured.
    before: String,
    text_len: usize,
    view_w: f32,
    cursor_x: f32,
    text_w: f32,
    // How far the text is scrolled left: to keep
    // the cursor in view, or as a finger panned it.
    scroll: f32,
}

/// A finger on the field, from where it went down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FieldDrag {
    start_x: f32,
    last_x: f32,
    // Past `TAP_SLOP`, so it pans the text
    // and its lift places no cursor.
    panning: bool,
}

impl FieldDrag {
    fn at(x: f32) -> Self {
        Self {
            start_x: x,
            last_x: x,
            panning: false,
        }
    }
}

/// Backspace or an arrow held down, which repeats once held long enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyRepeat {
    key: (u8, u8),
    // When the first frame saw the finger on it.
    down_ms: u32,
    fired: u32,
}

impl KeyRepeat {
    /// How many repeats are due by `now_ms`.
    fn due(self, now_ms: u32) -> u32 {
        let held = now_ms.wrapping_sub(self.down_ms);
        held.checked_sub(KEY_REPEAT_START_MS)
            .map_or(0, |past| 1 + past.div_euclid(KEY_REPEAT_INTERVAL_MS))
    }

    /// How long until the next repeat is due.
    fn next_in_ms(self, now_ms: u32) -> u32 {
        let held = now_ms.wrapping_sub(self.down_ms);
        held.checked_sub(KEY_REPEAT_START_MS).map_or_else(
            || KEY_REPEAT_START_MS - held,
            |past| KEY_REPEAT_INTERVAL_MS - past.rem_euclid(KEY_REPEAT_INTERVAL_MS),
        )
    }
}

/// The handle under the cursor that a tap
/// on the field shows, for dragging the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Thumb {
    // When a finger was last on it or the field,
    // which the hide delay counts from.
    touched_ms: u32,
    drag: Option<ThumbDrag>,
}

/// A finger on the thumb, from where it went down.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ThumbDrag {
    // On screen, since the thumb moves
    // with the cursor under the finger.
    down_x: f32,
    // In the text, where the cursor then stood.
    cursor_x: f32,
}

impl Thumb {
    fn touched(now_ms: u32) -> Self {
        Self {
            touched_ms: now_ms,
            drag: None,
        }
    }

    /// How long until it hides.
    /// A finger held on it touches it every frame,
    /// so the delay runs only once the finger is gone.
    fn hides_in_ms(self, now_ms: u32) -> u32 {
        THUMB_HIDE_MS.saturating_sub(now_ms.wrapping_sub(self.touched_ms))
    }
}

/// The long press of one key, from the finger landing on it to its popup bar.
///
/// It follows the key the press started on, not a touch: the Deck is single-touch,
/// and on multi-touch hardware a lift and a touch elsewhere could end a wait early.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) enum LongPressState {
    #[default]
    Idle,
    Waiting {
        row: u8,
        col: u8,
        start_ms: u32,
        popup: &'static str,
        key: FRect,
    },
    /// The bar is up, and a slide along it picks an alternate.
    Active {
        popup: &'static str,
        selected: Option<usize>,
        bar: FRect,
        /// One character's square cell, as wide as the key is tall.
        cell_w: f32,
    },
}

/// Sizes authored for [`REFERENCE_HEIGHT`], scaled to the keyboard's height.
#[derive(Clone, Copy, Debug)]
struct Scale(f32);

impl Scale {
    fn new(height: f32) -> Self {
        Self((height / REFERENCE_HEIGHT).max(0.6))
    }

    fn px(self, v: f32) -> f32 {
        v * self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Font size of a key's label at [`REFERENCE_HEIGHT`].
const fn key_font_size(code: KeyCode) -> f32 {
    match code {
        KeyCode::Char(_) => 34.0,
        KeyCode::Space | KeyCode::SwitchLayer(_) | KeyCode::TurnSymbolsPage => 22.0,
        KeyCode::Shift
        | KeyCode::Backspace
        | KeyCode::Enter
        | KeyCode::CursorLeft
        | KeyCode::CursorRight => 28.0,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channel values are clamped to 0-255"
)]
fn blend_color(a: Color, b: Color, t: f32) -> Color {
    let mix = |ca: u8, cb: u8| -> u8 {
        let v = f32::from(ca) + (f32::from(cb) - f32::from(ca)) * t;
        v as u8
    };
    Color::from_rgba(
        mix(a.red(), b.red()),
        mix(a.green(), b.green()),
        mix(a.blue(), b.blue()),
        mix(a.alpha(), b.alpha()),
    )
}

/// Icons the keys draw, registered with the renderer
/// ahead of a build, which has none at hand.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyboardIcons {
    shift: Option<SvgId>,
    backspace: Option<SvgId>,
    enter: Option<SvgId>,
    cursor_left: Option<SvgId>,
    cursor_right: Option<SvgId>,
}

impl KeyboardIcons {
    #[must_use]
    pub fn register(renderer: &mut dyn Renderer) -> Self {
        Self {
            shift: icons::shift_id(renderer),
            backspace: icons::backspace_id(renderer),
            enter: icons::enter_id(renderer),
            cursor_left: icons::arrow_left_id(renderer),
            cursor_right: icons::arrow_right_id(renderer),
        }
    }
}

/// What the touches since the last frame did, resolved against the keys on screen.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyboardInput<'a> {
    /// The element a finger lifted on,
    /// the one it went down on, and where on it.
    pub click: Option<(&'a str, TouchHit)>,
    /// The element a finger is held on, and where
    /// the finger is from its top-left corner.
    pub held: Option<(&'a str, TouchHit)>,
    /// Each finger's contact through the frame, which the field
    /// follows where the keys need only the click and the held key.
    pub strokes: &'a [Stroke],
}

impl<'a> KeyboardInput<'a> {
    fn clicked_key(self) -> Option<&'a str> {
        self.click.map(|(key, _)| key)
    }

    fn held_key(self) -> Option<&'a str> {
        self.held.map(|(key, _)| key)
    }
}

/// What [`KeyboardTree::apply`] made of a frame's touches.
#[derive(Debug)]
pub struct Applied {
    pub result: KeyboardResult,
    /// Whether they changed what the tree draws, so the next frame builds it
    /// rather than replaying the one on screen.
    pub redraw: bool,
}

/// Everything a keyboard's tree is built from, but its state.
#[derive(Clone, Copy, Debug)]
pub struct KeyboardTree<'a> {
    pub layout: &'a KeyboardLayout,
    pub theme: &'a KeyboardTheme,
    pub icons: KeyboardIcons,
    pub width: f32,
    pub height: f32,
}

/// A key where the current layer puts it.
struct PlacedKey<'a> {
    row: u8,
    col: u8,
    key: &'a Key,
    rect: FRect,
}

/// The parts of the screen the keyboard lays out,
/// authored for 480 px and scaled.
struct Geometry {
    scale: Scale,
    // The title over the text field, with Cancel and OK beside them.
    bar: FRect,
    title_h: f32,
    // The buttons as wide as their measured
    // labels, 0 for the layout to size them.
    cancel_w: f32,
    confirm_w: f32,
    field: FRect,
    font_size: f32,
    key_area: FRect,
}

impl Geometry {
    /// How much of the text the field shows,
    /// between its padding and with room for the cursor.
    fn field_view_w(&self) -> f32 {
        self.field.w - 2.0 * self.scale.px(FIELD_PAD) - self.scale.px(CURSOR_W)
    }
}

fn key_id(row: u8, col: u8) -> String {
    format!("kb::r{row}k{col}")
}

/// The touch key of the first key on `layout`'s letters layer whose code
/// `matches`, for driving the keyboard by touch from outside it.
#[must_use]
pub fn letters_touch_key(
    layout: &KeyboardLayout,
    matches: impl Fn(KeyCode) -> bool,
) -> Option<String> {
    (0_u8..)
        .zip(layout.active_rows(LayerId::Letters, false))
        .find_map(|(row, keys)| {
            (0_u8..)
                .zip(keys.iter())
                .find(|(_, key)| matches(key.code))
                .map(|(col, _)| key_id(row, col))
        })
}

impl KeyboardTree<'_> {
    fn geometry(&self, state: &KeyboardState) -> Geometry {
        let scale = Scale::new(self.height);
        let pad = scale.px(4.0);
        let inner_w = self.width - pad * 2.0;
        let title_h = if state.title.is_empty() {
            0.0
        } else {
            scale.px(TITLE_H)
        };
        let field_h = scale.px(FIELD_H);
        let bar = FRect {
            x: pad,
            y: pad,
            w: inner_w,
            h: title_h + field_h,
        };
        let view = &state.field;
        let button_w = |label_w: f32| {
            if view.font_size > 0.0 {
                label_w + 2.0 * scale.px(BUTTON_PAD)
            } else {
                0.0
            }
        };
        let cancel_w = button_w(view.cancel_label_w);
        let gap = scale.px(BAR_GAP);
        // Under `Confirm` the Enter slot confirms,
        // so the field takes OK's place.
        let (confirm_w, confirm_gap) = match state.enter_behavior {
            EnterBehavior::InsertNewline => (button_w(view.confirm_label_w), gap),
            EnterBehavior::Confirm => (0.0, 0.0),
        };
        let key_area_top = bar.y + bar.h + scale.px(8.0);
        Geometry {
            scale,
            bar,
            title_h,
            cancel_w,
            confirm_w,
            field: FRect {
                x: bar.x + cancel_w + gap,
                y: bar.y + title_h,
                w: bar.w - cancel_w - gap - confirm_w - confirm_gap,
                h: field_h,
            },
            font_size: scale.px(FIELD_FONT),
            key_area: FRect {
                x: pad,
                y: key_area_top,
                w: inner_w,
                h: self.height - key_area_top - pad,
            },
        }
    }

    /// The current layer's keys, each row split
    /// by the keys' unit widths and centred.
    fn placed_keys(&self, state: &KeyboardState, geometry: &Geometry) -> Vec<PlacedKey<'_>> {
        let rows = state.active_rows(self.layout);
        let area = geometry.key_area;
        let gap = geometry.scale.px(4.0);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a keyboard has a handful of rows"
        )]
        let row_count = rows.len() as f32;
        let row_h = (area.h - gap * (row_count - 1.0)) / row_count;
        let mut placed = Vec::new();
        for (row, keys) in (0_u8..).zip(rows.iter()) {
            let units: f32 = keys.iter().map(|key| key.width).sum();
            #[expect(clippy::cast_precision_loss, reason = "a row has a handful of keys")]
            let gaps = gap * (keys.len() as f32 - 1.0);
            let available = area.w - gaps;
            let used: f32 = keys
                .iter()
                .map(|key| key.width / units * available)
                .sum::<f32>()
                + gaps;
            let mut x = area.x + (area.w - used) / 2.0;
            let y = area.y + (row_h + gap) * f32::from(row);
            for (col, key) in (0_u8..).zip(keys.iter()) {
                let w = key.width / units * available;
                placed.push(PlacedKey {
                    row,
                    col,
                    key,
                    rect: FRect { x, y, w, h: row_h },
                });
                x += w + gap;
            }
        }
        placed
    }

    /// The keyboard's tree for `state`, with `held` drawn pressed:
    /// the element the tree reported a finger on after its last frame.
    #[must_use]
    pub fn build(&self, state: &KeyboardState, held: Option<&str>) -> Node {
        let geometry = self.geometry(state);
        let mut children = vec![self.bar(state, &geometry, held)];
        for placed in self.placed_keys(state, &geometry) {
            children.push(self.key(state, &placed, &geometry, held));
        }
        if let Some(thumb) = self.thumb(state, &geometry) {
            children.push(thumb);
        }
        if let Some(popup) = self.popup(state) {
            children.push(popup);
        }
        Node::Column(
            PropsData {
                width: self.width,
                height: self.height,
                background: self.theme.background,
                ..PropsData::default()
            },
            children,
        )
    }

    /// Cancel, and OK while the Enter slot is Return,
    /// each as wide as its label, the field taking the rest.
    fn bar(&self, state: &KeyboardState, geometry: &Geometry, held: Option<&str>) -> Node {
        let mut middle = Vec::new();
        if geometry.title_h > 0.0 {
            middle.push(self.title(state, geometry));
        }
        middle.push(self.field(state, geometry));
        let mut row = vec![
            Self::bar_button(
                CANCEL_KEY,
                &state.cancel_label,
                geometry.cancel_w,
                self.theme.cancel,
                geometry,
                held,
            ),
            Node::Column(
                PropsData {
                    flex: 1.0,
                    ..PropsData::default()
                },
                middle,
            ),
        ];
        if state.enter_behavior == EnterBehavior::InsertNewline {
            row.push(Self::bar_button(
                CONFIRM_KEY,
                &state.confirm_label,
                geometry.confirm_w,
                self.theme.confirm,
                geometry,
                held,
            ));
        }
        Node::Row(
            PropsData {
                gap: geometry.scale.px(BAR_GAP),
                cross_align: CrossAlign::End,
                ..placed(geometry.bar)
            },
            row,
        )
    }

    fn title(&self, state: &KeyboardState, geometry: &Geometry) -> Node {
        let size = geometry.font_size;
        Node::Canvas {
            props: PropsData {
                height: geometry.title_h,
                ..PropsData::default()
            },
            touch_key: None,
            draws: vec![Draw::text(
                geometry.scale.px(FIELD_PAD),
                (geometry.title_h - size * 1.3) / 2.0,
                state.title.clone(),
                text_style(size, self.theme.input.fg, TextAlign::Left),
            )],
        }
    }

    /// The face is the container's own background,
    /// and a canvas covering it takes the touch
    /// and darkens a skin with no pressed bitmap.
    fn bar_button(
        id: &str,
        label: &str,
        width: f32,
        style: KeyStyle,
        geometry: &Geometry,
        held: Option<&str>,
    ) -> Node {
        let pressed = held == Some(id);
        let padding = || Node::Canvas {
            props: PropsData {
                width: geometry.scale.px(BUTTON_PAD),
                ..PropsData::default()
            },
            touch_key: None,
            draws: Vec::new(),
        };
        let mut face = PropsData {
            width,
            height: geometry.field.h,
            cross_align: CrossAlign::Center,
            ..PropsData::default()
        };
        let mut cover = PropsData {
            inset_top: 0.0,
            inset_right: 0.0,
            inset_bottom: 0.0,
            inset_left: 0.0,
            ..PropsData::default()
        };
        match style {
            KeyStyle::Flat {
                bg,
                bg_pressed,
                border,
                ..
            } => {
                face.background = if pressed { bg_pressed } else { bg };
                face.border_radius = geometry.scale.px(6.0);
                if border.alpha() > 0 {
                    face.border_width = 1.0;
                    face.border_color = border;
                }
            }
            KeyStyle::NinePatch {
                normal,
                pressed: pressed_face,
                ..
            } => {
                let shown = match pressed_face {
                    Some(pressed_face) if pressed => pressed_face,
                    _ => normal,
                };
                face.bg_np_id = shown.bitmap_id;
                face.bg_np_left = shown.left;
                face.bg_np_top = shown.top;
                face.bg_np_right = shown.right;
                face.bg_np_bottom = shown.bottom;
                if pressed && pressed_face.is_none() {
                    cover.background = Color::from_rgba(0, 0, 0, 64);
                }
            }
        }
        let size = geometry.scale.px(BUTTON_FONT);
        let fg = style_fg(style, if pressed { 1.0 } else { 0.0 });
        Node::Row(
            face,
            vec![
                Node::Canvas {
                    props: cover,
                    touch_key: Some(id.to_owned()),
                    draws: Vec::new(),
                },
                padding(),
                Node::Paragraph {
                    props: PropsData::default(),
                    base_style: text_style(size, fg, TextAlign::Left),
                    spans: vec![Span::plain(label)],
                },
                padding(),
            ],
        )
    }

    /// The typed text scrolled by [`FieldView::scroll`], with the cursor after the text before it.
    /// One canvas, so the text scrolled out of view is cut at the field's edges.
    fn field(&self, state: &KeyboardState, geometry: &Geometry) -> Node {
        let size = geometry.font_size;
        let input = self.theme.input;
        let line_h = size * 1.3;
        let top = (geometry.field.h - line_h) / 2.0;
        let left = geometry.scale.px(FIELD_PAD) - state.field.scroll;
        let (text, color) = if state.text.is_empty() {
            (&state.placeholder, input.placeholder)
        } else {
            (&state.text, input.fg)
        };
        let cursor = if state.cursor_shown() {
            input.cursor
        } else {
            input.cursor.with_alpha(0.0)
        };
        Node::Row(
            PropsData {
                background: input.bg,
                border_radius: geometry.scale.px(6.0),
                height: geometry.field.h,
                ..PropsData::default()
            },
            vec![Node::Canvas {
                props: PropsData {
                    flex: 1.0,
                    ..PropsData::default()
                },
                touch_key: Some(FIELD_KEY.to_owned()),
                draws: vec![
                    Draw::text(
                        left,
                        top,
                        text.clone(),
                        text_style(size, color, TextAlign::Left),
                    ),
                    kept_dynamic(Draw::rect(
                        left + state.field.cursor_x,
                        top,
                        geometry.scale.px(CURSOR_W),
                        line_h,
                        cursor,
                    )),
                ],
            }],
        )
    }

    /// A teardrop in the cursor's colour, its point
    /// at the cursor's foot, while the cursor is in view.
    ///
    /// Its touch region is a square as tall
    /// as the field, which holds the whole drop.
    fn thumb(&self, state: &KeyboardState, geometry: &Geometry) -> Option<Node> {
        state.thumb?;
        let in_view = state.field.cursor_x - state.field.scroll;
        if !(0.0..=geometry.field_view_w()).contains(&in_view) {
            return None;
        }
        let line_h = geometry.font_size * 1.3;
        let side = geometry.field.h;
        let foot_x = geometry.field.x
            + geometry.scale.px(FIELD_PAD)
            + in_view
            + geometry.scale.px(CURSOR_W) / 2.0;
        let foot_y = geometry.field.y + f32::midpoint(geometry.field.h, line_h);
        let radius = geometry.scale.px(THUMB_W) / 2.0;
        let centre = (side / 2.0, radius * std::f32::consts::SQRT_2);
        // One outline from the point round the circle's lower three quarters,
        // whose ends at -45° and 225° are where the point's edges touch the circle.
        // Drawn as a single fill, so no seam shows where point and circle meet.
        let mut outline = vec![(centre.0, 0.0)];
        for step in 0..=THUMB_ARC_STEPS {
            let angle = (270.0 * f32::from(step) / f32::from(THUMB_ARC_STEPS) - 45.0).to_radians();
            outline.push((
                centre.0 + radius * angle.cos(),
                centre.1 + radius * angle.sin(),
            ));
        }
        Some(Node::Canvas {
            props: placed(FRect {
                x: foot_x - side / 2.0,
                // Raised by half the caret's width, where the point's 45° edges
                // are as far apart as the caret is wide, so the caret runs into them.
                y: foot_y - geometry.scale.px(CURSOR_W) / 2.0,
                w: side,
                h: side,
            }),
            touch_key: Some(THUMB_KEY.to_owned()),
            draws: vec![Draw::fill_path(outline, self.theme.input.cursor, false)],
        })
    }

    /// A key at rest, with its pressed face and label
    /// drawn over it while it is held or just released.
    ///
    /// Every key ends its resting draws with a still, empty one
    /// counted dynamic, and the press goes after it, all of it animated.
    ///
    /// The static half is keyed in segments split where each canvas's dynamic draws begin,
    /// so a split that is always there leaves the key alone when a press comes and goes.
    /// The empty draw sits outside the key, past the pixel of fringe damage pads a draw by,
    /// so an idle key repaints nothing,
    /// and a lit one repaints only its own box, the most its text and path can be bounded to.
    fn key(
        &self,
        state: &KeyboardState,
        placed: &PlacedKey<'_>,
        geometry: &Geometry,
        held: Option<&str>,
    ) -> Node {
        let id = key_id(placed.row, placed.col);
        let lit = if held == Some(id.as_str()) {
            Some(Lit::Held)
        } else {
            state
                .release_fade
                .is_some_and(|fade| {
                    fade.key == (placed.row, placed.col) && fade.left(state.monotonic_ms) > 0.0
                })
                .then_some(Lit::Fading)
        };
        let confirm =
            placed.key.code == KeyCode::Enter && state.enter_behavior == EnterBehavior::Confirm;
        let (style, hint) = if confirm {
            (self.theme.confirm, self.theme.keys.hint)
        } else {
            resolve_key_style(self.theme, placed.key.code, state.shift)
        };
        let label = confirm.then_some(state.confirm_label.as_str());
        let radius = key_radius(geometry);
        let mut draws = self.key_content(placed, geometry.scale, style.fg(), hint, label);
        draws.push(kept_dynamic(Draw::rect(
            -4.0,
            -4.0,
            0.0,
            0.0,
            Color::default(),
        )));
        if let Some(lit) = lit {
            let local = FRect {
                x: 0.0,
                y: 0.0,
                ..placed.rect
            };
            let mut press = pressed_face(style, local, radius);
            press.extend(self.key_content(placed, geometry.scale, style.fg_pressed(), hint, label));
            draws.extend(press.into_iter().map(|draw| match lit {
                Lit::Held => kept_dynamic(draw),
                Lit::Fading => draw.animate(
                    AnimProperty::Alpha,
                    1.0,
                    0.0,
                    RELEASE_FADE_MS,
                    Easing::Linear,
                    LoopMode::Once,
                ),
            }));
        }
        styled_key(style, placed.rect, radius, 0.0, &id, draws)
    }

    /// The key's icon or label, `label` worded
    /// by the screen in place of either.
    fn key_content(
        &self,
        placed: &PlacedKey<'_>,
        scale: Scale,
        fg: Color,
        hint: Color,
        label: Option<&str>,
    ) -> Vec<Draw> {
        let key = placed.key;
        let FRect { w, h, .. } = placed.rect;
        let size = scale.px(key_font_size(key.code));
        if let Some(label) = label {
            return vec![Draw::text(
                w / 2.0,
                (h - size * 1.3) / 2.0,
                label,
                text_style(size, fg, TextAlign::Center),
            )];
        }
        let icon = match key.code {
            KeyCode::Shift if key.label.is_empty() => self.icons.shift,
            KeyCode::Backspace if key.label.is_empty() => self.icons.backspace,
            KeyCode::Enter if key.label.is_empty() => self.icons.enter,
            KeyCode::CursorLeft if key.label.is_empty() => self.icons.cursor_left,
            KeyCode::CursorRight if key.label.is_empty() => self.icons.cursor_right,
            KeyCode::Char(_)
            | KeyCode::Backspace
            | KeyCode::Enter
            | KeyCode::Space
            | KeyCode::Shift
            | KeyCode::CursorLeft
            | KeyCode::CursorRight
            | KeyCode::SwitchLayer(_)
            | KeyCode::TurnSymbolsPage => None,
        };
        if let Some(icon) = icon {
            let icon_size = scale.px(28.0);
            return vec![
                Draw::svg_id(
                    (w - icon_size) / 2.0,
                    (h - icon_size) / 2.0,
                    icon_size,
                    icon_size,
                    Some(icon),
                    fg,
                )
                .with_anti_alias(),
            ];
        }
        let mut draws = vec![Draw::text(
            w / 2.0,
            (h - size * 1.3) / 2.0,
            key.label,
            text_style(size, fg, TextAlign::Center),
        )];
        if let Some(hint_ch) = key.popup.chars().next() {
            let hint_size = (h * 0.35).min(scale.px(20.0));
            let hint_pad = hint_size * 0.2;
            draws.push(Draw::text(
                w - hint_pad,
                hint_pad,
                hint_ch.to_string(),
                text_style(hint_size, hint, TextAlign::Right),
            ));
        }
        draws
    }

    /// The long-press bar of alternate characters, while it is up.
    fn popup(&self, state: &KeyboardState) -> Option<Node> {
        let LongPressState::Active {
            popup,
            selected,
            bar,
            cell_w,
        } = &state.long_press
        else {
            return None;
        };
        let pad = cell_w * POPUP_PAD_RATIO;
        let size = cell_w * 0.55;
        let style = self.theme.popup;
        let mut draws = Vec::new();
        for (i, ch) in popup.chars().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a popup holds a few characters")]
            let cell_x = pad + i as f32 * cell_w;
            let fg = if *selected == Some(i) {
                draws.push(Draw::circle(
                    cell_x + cell_w / 2.0,
                    pad + cell_w / 2.0,
                    cell_w * 0.41,
                    style.selected_bg,
                ));
                style.selected_fg
            } else {
                style.fg
            };
            draws.push(Draw::text(
                cell_x + cell_w / 2.0,
                pad + (cell_w - size * 1.3) / 2.0,
                ch.to_string(),
                text_style(size, fg, TextAlign::Center),
            ));
        }
        Some(Node::Column(
            PropsData {
                background: style.bg,
                border_radius: bar.h / 2.0,
                ..placed(*bar)
            },
            vec![Node::Canvas {
                props: PropsData {
                    flex: 1.0,
                    ..PropsData::default()
                },
                touch_key: None,
                draws,
            }],
        ))
    }

    /// Fold `input` into `state` before the frame that shows it is built:
    /// advance its clock by `delta_ms`, type what was tapped, and run
    /// the long press of the held key.
    ///
    /// `renderer` measures the bar's text, which the build lays out by.
    pub fn apply(
        &self,
        state: &mut KeyboardState,
        input: KeyboardInput<'_>,
        delta_ms: u32,
        audio: &mut dyn AudioSink,
        renderer: &mut dyn Renderer,
    ) -> Applied {
        let cursor_was_shown = state.cursor_shown();
        let thumb_was_shown = state.thumb.is_some();
        state.tick(delta_ms);
        if state
            .thumb
            .is_some_and(|thumb| thumb.hides_in_ms(state.monotonic_ms) == 0)
        {
            state.thumb = None;
        }
        let done = |result| Applied {
            result,
            redraw: false,
        };
        match input.clicked_key() {
            Some(CANCEL_KEY) => return done(KeyboardResult::Cancelled),
            Some(CONFIRM_KEY) => return done(KeyboardResult::Confirmed(state.text.clone())),
            Some(_) | None => {}
        }
        let geometry = self.geometry(state);
        let keys = self.placed_keys(state, &geometry);
        let mut redraw = false;
        let popup_up = matches!(state.long_press, LongPressState::Active { .. });
        if !popup_up
            && let Some(click) = input.clicked_key()
            && let Some(tapped) = keys
                .iter()
                .find(|placed| key_id(placed.row, placed.col) == click)
        {
            // A key that repeated while held has
            // typed already, so its release only fades.
            let repeated = state
                .key_repeat
                .is_some_and(|repeat| repeat.key == (tapped.row, tapped.col) && repeat.fired > 0);
            let press = if repeated {
                Press::Acted
            } else {
                state.press(tapped.key.code, audio)
            };
            match press {
                Press::Confirm => return done(KeyboardResult::Confirmed(state.text.clone())),
                Press::Acted => {
                    state.release_fade = Some(ReleaseFade {
                        key: (tapped.row, tapped.col),
                        at_ms: state.monotonic_ms,
                    });
                    redraw = true;
                }
                Press::Inert => {}
            }
        }
        redraw |= Self::key_repeat(state, &keys, input, audio);
        let long_press_before = state.long_press.clone();
        Self::long_press(state, &keys, &geometry, input, audio);
        let field_before = state.field.clone();
        self.field_touch(state, input, renderer);
        self.thumb_touch(state, input, renderer);
        self.measure_field(state, renderer);
        Applied {
            result: KeyboardResult::Editing,
            redraw: redraw
                || state.long_press != long_press_before
                || state.cursor_shown() != cursor_was_shown
                || state.field != field_before
                || state.thumb.is_some() != thumb_was_shown,
        }
    }

    /// Measure what changed of the bar since the last frame,
    /// and once the text or cursor moves, scroll just far enough to show the cursor.
    #[expect(
        clippy::float_cmp,
        reason = "sizes the geometry derives the same way every frame, so any change is a real one"
    )]
    fn measure_field(&self, state: &mut KeyboardState, renderer: &mut dyn Renderer) {
        let font_size = self.geometry(state).font_size;
        let mut width = |text: &str, size: f32| text_width(renderer, text, size);
        let rescaled = state.field.font_size != font_size;
        let label_size = Scale::new(self.height).px(BUTTON_FONT);
        if rescaled {
            state.field.font_size = font_size;
        }
        if rescaled || state.field.cancel_label != state.cancel_label {
            state.field.cancel_label_w = width(&state.cancel_label, label_size);
            state.cancel_label.clone_into(&mut state.field.cancel_label);
        }
        if rescaled || state.field.confirm_label != state.confirm_label {
            state.field.confirm_label_w = width(&state.confirm_label, label_size);
            state
                .confirm_label
                .clone_into(&mut state.field.confirm_label);
        }
        let view_w = self.geometry(state).field_view_w();
        #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
        let before = &state.text[..state.cursor];
        if !rescaled
            && state.field.before == before
            && state.field.text_len == state.text.len()
            && state.field.view_w == view_w
        {
            return;
        }
        let cursor_x = width(before, font_size);
        let text_w = if state.cursor == state.text.len() {
            cursor_x
        } else {
            width(&state.text, font_size)
        };
        let field = &mut state.field;
        before.clone_into(&mut field.before);
        field.text_len = state.text.len();
        field.view_w = view_w;
        field.cursor_x = cursor_x;
        field.text_w = text_w;
        field.scroll = field
            .scroll
            .min(cursor_x)
            .min((text_w - view_w).max(0.0))
            .max(cursor_x - view_w)
            .max(0.0);
    }

    /// Pan the field under a finger dragged past [`TAP_SLOP`],
    /// or put the cursor where a finger that stayed within it lifted.
    fn field_touch(
        &self,
        state: &mut KeyboardState,
        input: KeyboardInput<'_>,
        renderer: &mut dyn Renderer,
    ) {
        let geometry = self.geometry(state);
        let slop = geometry.scale.px(TAP_SLOP);
        let max_scroll = (state.field.text_w - geometry.field_view_w()).max(0.0);
        let mut carried = state.field_drag.take();
        for stroke in input
            .strokes
            .iter()
            .filter(|stroke| stroke.key == FIELD_KEY)
        {
            let &(down_x, _) = stroke
                .path
                .first()
                .expect("BUG: a stroke starts where it went down or was left");
            let mut drag = carried
                .take()
                .filter(|_| !stroke.began)
                .unwrap_or(FieldDrag::at(down_x));
            for &(x, _) in &stroke.path {
                drag.panning |= (x - drag.start_x).abs() > slop;
                if drag.panning {
                    state.field.scroll =
                        (state.field.scroll + drag.last_x - x).clamp(0.0, max_scroll);
                }
                drag.last_x = x;
            }
            if let Some(thumb) = &mut state.thumb {
                thumb.touched_ms = state.monotonic_ms;
            }
            match stroke.end {
                StrokeEnd::Held => carried = Some(drag),
                StrokeEnd::LiftedOn if !drag.panning => {
                    let x = drag.last_x - geometry.scale.px(FIELD_PAD) + state.field.scroll;
                    let at = nearest_boundary(&state.text, x, |prefix| {
                        text_width(renderer, prefix, geometry.font_size)
                    });
                    state.place_cursor(at);
                    state.thumb = Some(Thumb::touched(state.monotonic_ms));
                }
                StrokeEnd::LiftedOn | StrokeEnd::LiftedOff | StrokeEnd::Cancelled => {}
            }
        }
        state.field_drag = carried;
    }

    /// Move the cursor under a finger dragging the thumb, as far
    /// through the text as the finger has gone since it went down.
    ///
    /// Past either edge of the field the cursor goes on into the text out of view,
    /// and [`Self::measure_field`] scrolls it back in, one move at a time.
    fn thumb_touch(
        &self,
        state: &mut KeyboardState,
        input: KeyboardInput<'_>,
        renderer: &mut dyn Renderer,
    ) {
        let font_size = self.geometry(state).font_size;
        for stroke in input
            .strokes
            .iter()
            .filter(|stroke| stroke.key == THUMB_KEY)
        {
            let Some(thumb) = state.thumb else {
                return;
            };
            let on_screen = |&(x, _): &(f32, f32)| stroke.bounds.x + x;
            let down = stroke
                .path
                .first()
                .expect("BUG: a stroke starts where it went down or was left");
            let drag = thumb.drag.filter(|_| !stroke.began).unwrap_or(ThumbDrag {
                down_x: on_screen(down),
                cursor_x: state.field.cursor_x,
            });
            let last = stroke
                .path
                .last()
                .expect("BUG: a stroke starts where it went down or was left");
            let x = drag.cursor_x + on_screen(last) - drag.down_x;
            let at = nearest_boundary(&state.text, x, |prefix| {
                text_width(renderer, prefix, font_size)
            });
            state.place_cursor(at);
            state.thumb = Some(Thumb {
                touched_ms: state.monotonic_ms,
                drag: (stroke.end == StrokeEnd::Held).then_some(drag),
            });
        }
    }

    /// Repeat Backspace or an arrow while it is held,
    /// firing the repeats due since the last frame,
    /// up to [`MAX_REPEATS_PER_FRAME`], so the rate
    /// holds through a slow frame. Whether any fired.
    fn key_repeat(
        state: &mut KeyboardState,
        keys: &[PlacedKey<'_>],
        input: KeyboardInput<'_>,
        audio: &mut dyn AudioSink,
    ) -> bool {
        let held = input
            .held_key()
            .and_then(|held| {
                keys.iter()
                    .find(|placed| key_id(placed.row, placed.col) == held)
            })
            .filter(|placed| {
                matches!(
                    placed.key.code,
                    KeyCode::Backspace | KeyCode::CursorLeft | KeyCode::CursorRight
                )
            });
        let Some(placed) = held else {
            state.key_repeat = None;
            return false;
        };
        let at = (placed.row, placed.col);
        let mut repeat = state
            .key_repeat
            .filter(|repeat| repeat.key == at)
            .unwrap_or(KeyRepeat {
                key: at,
                down_ms: state.monotonic_ms,
                fired: 0,
            });
        let due = repeat.due(state.monotonic_ms);
        let fired_any = repeat.fired < due;
        repeat.fired = repeat.fired.max(due.saturating_sub(MAX_REPEATS_PER_FRAME));
        while repeat.fired < due {
            repeat.fired += 1;
            state.press(placed.key.code, audio);
            if placed.key.code == KeyCode::Backspace && repeat.fired > DELETE_ACCELERATE_AT {
                state.backspace();
            }
        }
        state.key_repeat = Some(repeat);
        fired_any
    }

    fn long_press(
        state: &mut KeyboardState,
        keys: &[PlacedKey<'_>],
        geometry: &Geometry,
        input: KeyboardInput<'_>,
        audio: &mut dyn AudioSink,
    ) {
        let held_key = input.held_key().and_then(|held| {
            keys.iter()
                .find(|placed| key_id(placed.row, placed.col) == held)
        });
        // A key slid onto starts its own wait at once:
        // no frame follows a held finger to start it later.
        let wait_on = |placed: &PlacedKey<'_>| {
            if placed.key.popup.is_empty() {
                LongPressState::Idle
            } else {
                LongPressState::Waiting {
                    row: placed.row,
                    col: placed.col,
                    start_ms: state.monotonic_ms,
                    popup: placed.key.popup,
                    key: placed.rect,
                }
            }
        };
        match (&state.long_press, held_key) {
            (LongPressState::Idle, Some(placed)) => state.long_press = wait_on(placed),
            (LongPressState::Waiting { row, col, .. }, Some(placed))
                if (placed.row, placed.col) != (*row, *col) =>
            {
                state.long_press = wait_on(placed);
            }
            (LongPressState::Waiting { .. }, None) => state.long_press = LongPressState::Idle,
            (LongPressState::Active { .. }, None) => {
                if let LongPressState::Active {
                    popup, selected, ..
                } = std::mem::take(&mut state.long_press)
                    && let Some(ch) = selected.and_then(|i| popup.chars().nth(i))
                {
                    state.insert_char(ch);
                    crate::sound::play(audio, crate::KeySound::Standard);
                }
            }
            (
                LongPressState::Idle
                | LongPressState::Waiting { .. }
                | LongPressState::Active { .. },
                _,
            ) => {}
        }
        if let LongPressState::Waiting {
            start_ms,
            popup,
            key,
            ..
        } = state.long_press
            && state.monotonic_ms.wrapping_sub(start_ms) >= LONG_PRESS_MS
        {
            state.long_press = popup_bar(popup, key, geometry.scale);
        }
        if let LongPressState::Active {
            popup,
            selected,
            bar,
            cell_w,
        } = &mut state.long_press
            && let Some(placed) = held_key
            && let Some((_, hit)) = input.held
        {
            let pad = *cell_w * POPUP_PAD_RATIO;
            let rel_x = placed.rect.x + hit.x - bar.x - pad;
            let content_w = bar.w - 2.0 * pad;
            *selected = (rel_x >= 0.0 && rel_x < content_w)
                .then(|| {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a non-negative offset over a few cells"
                    )]
                    let index = (rel_x / *cell_w) as usize;
                    index
                })
                .filter(|&index| index < popup.chars().count());
        }
    }

    /// Whether `state` alone keeps the next frame building the tree rather than replaying it:
    /// a long press shows its bar.
    /// What [`Applied::redraw`] says comes on top.
    ///
    /// A held key draws nothing new until its long press is due,
    /// which [`Self::long_press_due_in_ms`] schedules instead,
    /// and a released key fades as a tree animation, which replays.
    #[must_use]
    pub fn needs_rebuild(state: &KeyboardState) -> bool {
        matches!(state.long_press, LongPressState::Active { .. })
    }

    /// How long until `state` next changes what the keyboard shows on its own:
    /// the cursor blinks, the held key's long press opens its bar or it repeats,
    /// or the thumb hides.
    #[must_use]
    pub fn next_change_in_ms(state: &KeyboardState) -> u32 {
        let thumb_hides = state
            .thumb
            .map(|thumb| thumb.hides_in_ms(state.monotonic_ms));
        let repeats = state
            .key_repeat
            .map(|repeat| repeat.next_in_ms(state.monotonic_ms));
        [Self::long_press_due_in_ms(state), thumb_hides, repeats]
            .into_iter()
            .flatten()
            .fold(state.cursor_blink_due_in_ms(), u32::min)
    }

    /// How long until the held key's long press
    /// opens its bar, if one is waiting.
    #[must_use]
    pub fn long_press_due_in_ms(state: &KeyboardState) -> Option<u32> {
        match state.long_press {
            LongPressState::Waiting { start_ms, .. } => {
                Some(LONG_PRESS_MS.saturating_sub(state.monotonic_ms.wrapping_sub(start_ms)))
            }
            LongPressState::Idle | LongPressState::Active { .. } => None,
        }
    }
}

/// The bar of `popup`'s characters over `key`, or under it at the top.
fn popup_bar(popup: &'static str, key: FRect, scale: Scale) -> LongPressState {
    let cell_w = key.h;
    let pad = cell_w * POPUP_PAD_RATIO;
    #[expect(clippy::cast_precision_loss, reason = "a popup holds a few characters")]
    let w = cell_w * popup.chars().count() as f32 + 2.0 * pad;
    let h = cell_w + 2.0 * pad;
    let gap = scale.px(4.0);
    let above = key.y - h - gap;
    LongPressState::Active {
        popup,
        selected: None,
        bar: FRect {
            x: (key.x + key.w / 2.0 - w / 2.0).max(0.0),
            y: if above >= 0.0 {
                above
            } else {
                key.y + key.h + gap
            },
            w,
            h,
        },
        cell_w,
    }
}

/// The highlight a tapped key keeps for a moment after the tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReleaseFade {
    pub(crate) key: (u8, u8),
    /// The keyboard's clock at the tap.
    pub(crate) at_ms: u32,
}

impl ReleaseFade {
    /// How much of the highlight is left at `now_ms`, from 1 at the tap to 0.
    fn left(self, now_ms: u32) -> f32 {
        let since = now_ms.wrapping_sub(self.at_ms).min(RELEASE_FADE_MS);
        #[expect(clippy::cast_precision_loss, reason = "clamped to the fade's length")]
        let since = since as f32;
        #[expect(clippy::cast_precision_loss, reason = "a short constant")]
        let fade = RELEASE_FADE_MS as f32;
        1.0 - since / fade
    }
}

fn style_fg(style: KeyStyle, highlight: f32) -> Color {
    if highlight > 0.0 {
        blend_color(style.fg(), style.fg_pressed(), highlight)
    } else {
        style.fg()
    }
}

/// A key's face in `style`, lit by `highlight`,
/// around a touchable canvas of `draws`.
///
/// The face is a container, since a canvas takes no corner radius.
fn styled_key(
    style: KeyStyle,
    rect: FRect,
    radius: f32,
    highlight: f32,
    id: &str,
    mut draws: Vec<Draw>,
) -> Node {
    let mut props = placed(rect);
    match style {
        KeyStyle::Flat {
            bg,
            bg_pressed,
            border,
            ..
        } => {
            props.background = if highlight > 0.0 {
                blend_color(bg, bg_pressed, highlight)
            } else {
                bg
            };
            props.border_radius = radius;
            if border.alpha() > 0 {
                props.border_width = 1.0;
                props.border_color = border;
            }
        }
        KeyStyle::NinePatch {
            normal, pressed, ..
        } => {
            let face = if highlight > 0.5 {
                pressed.unwrap_or(normal)
            } else {
                normal
            };
            let mut underneath = vec![Draw::NinePatch {
                x: 0.0,
                y: 0.0,
                w: rect.w,
                h: rect.h,
                nine_patch: face,
            }];
            if highlight > 0.0 && pressed.is_none() {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "alpha clamped to 0-255"
                )]
                let alpha = (64.0 * highlight) as u8;
                underneath.push(Draw::rect(
                    0.0,
                    0.0,
                    rect.w,
                    rect.h,
                    Color::from_rgba(0, 0, 0, alpha),
                ));
            }
            underneath.append(&mut draws);
            draws = underneath;
        }
    }
    Node::Column(
        props,
        vec![Node::Canvas {
            props: PropsData {
                flex: 1.0,
                ..PropsData::default()
            },
            touch_key: Some(id.to_owned()),
            draws,
        }],
    )
}

/// How the overlay lights a key.
#[derive(Clone, Copy)]
enum Lit {
    /// Under the finger, pressed.
    Held,
    /// Just released, fading out over [`RELEASE_FADE_MS`].
    /// A tree animation rather than a colour each frame picks, so the fade replays the tree.
    /// It starts the first frame it is drawn, and a rebuild during the fade draws it unchanged,
    /// so it carries on.
    Fading,
}

/// `draw` held at its look but counted dynamic, as [`bmc_render::ui::partition::draw_is_dynamic`]
/// counts any draw with an animation, so changing it never patches the static layer.
fn kept_dynamic(draw: Draw) -> Draw {
    draw.animate(
        AnimProperty::Alpha,
        1.0,
        1.0,
        1,
        Easing::Linear,
        LoopMode::Once,
    )
}

fn key_radius(geometry: &Geometry) -> f32 {
    geometry.scale.px(4.0)
}

/// The face a pressed key in `style` shows at `rect`, to draw over the key at rest.
fn pressed_face(style: KeyStyle, rect: FRect, radius: f32) -> Vec<Draw> {
    match style {
        KeyStyle::Flat { bg_pressed, .. } => {
            vec![Draw::fill_path(
                rounded_rect(rect, radius),
                bg_pressed,
                false,
            )]
        }
        KeyStyle::NinePatch {
            pressed: Some(pressed),
            ..
        } => vec![Draw::NinePatch {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            nine_patch: pressed,
        }],
        KeyStyle::NinePatch { pressed: None, .. } => vec![Draw::rect(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            Color::from_rgba(0, 0, 0, 64),
        )],
    }
}

/// The outline of `rect` with corners of `radius`, as a path's points.
fn rounded_rect(rect: FRect, radius: f32) -> Vec<(f32, f32)> {
    const CORNER_STEPS: u8 = 4;
    let FRect { x, y, w, h } = rect;
    let r = radius.min(w / 2.0).min(h / 2.0);
    let corners = [
        (x + w - r, y + r, -std::f32::consts::FRAC_PI_2),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, std::f32::consts::FRAC_PI_2),
        (x + r, y + r, std::f32::consts::PI),
    ];
    corners
        .into_iter()
        .flat_map(|(cx, cy, start)| {
            (0..=CORNER_STEPS).map(move |step| {
                let angle =
                    start + std::f32::consts::FRAC_PI_2 * f32::from(step) / f32::from(CORNER_STEPS);
                (cx + r * angle.cos(), cy + r * angle.sin())
            })
        })
        .collect()
}

/// Props placing a node at `rect`, out of its parent's flow.
fn placed(rect: FRect) -> PropsData {
    PropsData {
        inset_left: rect.x,
        inset_top: rect.y,
        width: rect.w,
        height: rect.h,
        ..PropsData::default()
    }
}

/// How wide `text` is at `size`, as the field draws it.
fn text_width(renderer: &mut dyn Renderer, text: &str, size: f32) -> f32 {
    let style = text_style(size, Color::default(), TextAlign::Left);
    renderer
        .measure_paragraph(&style, &[Span::plain(text)], None)
        .0
}

/// The char boundary of `text` nearest `x` along it,
/// found by a binary search over measured prefixes.
#[expect(clippy::string_slice, reason = "only char boundaries are sliced at")]
fn nearest_boundary(text: &str, x: f32, mut width: impl FnMut(&str) -> f32) -> usize {
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(text.len()))
        .collect();
    let first_past = boundaries.partition_point(|&at| width(&text[..at]) < x);
    let Some(&past) = boundaries.get(first_past) else {
        return text.len();
    };
    let Some(&before) = first_past.checked_sub(1).and_then(|i| boundaries.get(i)) else {
        return past;
    };
    if x - width(&text[..before]) <= width(&text[..past]) - x {
        before
    } else {
        past
    }
}

fn text_style(size: f32, color: Color, align: TextAlign) -> TextStyle {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive font size in whole pixels"
    )]
    let size = size.round() as u32;
    TextStyle {
        size,
        color,
        align,
        line_height: 1.3,
        text_overflow: TextOverflow::Clip,
        ..TextStyle::default()
    }
}

#[cfg(test)]
mod tests;
