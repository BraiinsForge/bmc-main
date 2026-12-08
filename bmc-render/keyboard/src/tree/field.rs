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

//! The text field: drawing it with its show button and thumb,
//! measuring and scrolling it, and the touches on it.

use bmc_render::interaction::StrokeEnd;
use bmc_render::renderer::Renderer;
use bmc_render::ui::{Draw, Node, PropsData, TextAlign};
use unicode_segmentation::UnicodeSegmentation;

use super::{
    BUTTON_FONT, CURSOR_W, FIELD_KEY, FIELD_PAD, FRect, FieldDrag, FieldGesture, Geometry,
    KeyboardInput, KeyboardTree, MULTI_TAP_TINT, SHOW_KEY, Scale, TAP_SLOP, THUMB_ARC_STEPS,
    THUMB_KEY, THUMB_W, Thumb, ThumbDrag, kept_dynamic, placed, text_style, text_width,
};
use crate::KeyboardState;

impl KeyboardTree<'_> {
    /// The typed text scrolled by [`super::FieldView::scroll`], with the cursor after the text before it.
    /// One canvas, so the text scrolled out of view is cut at the field's edges.
    pub(super) fn field(&self, state: &KeyboardState, geometry: &Geometry) -> Node {
        let size = geometry.font_size;
        let input = self.theme.input;
        let line_h = size * 1.3;
        let top = (geometry.field.h - line_h) / 2.0;
        let left = geometry.scale.px(FIELD_PAD) - state.field.scroll;
        let (text, color) = if state.text.is_empty() {
            (state.placeholder.clone(), input.placeholder)
        } else {
            (state.shown_text().into_owned(), input.fg)
        };
        let cursor = if state.cursor_shown() {
            input.cursor
        } else {
            input.cursor.with_alpha(0.0)
        };
        let mut draws = Vec::new();
        if state.field.multi_tap_at.is_some() {
            draws.push(Draw::rect(
                left + state.field.multi_tap_x,
                top,
                state.field.cursor_x - state.field.multi_tap_x,
                line_h,
                input.cursor.with_alpha(MULTI_TAP_TINT),
            ));
        }
        draws.push(Draw::text(
            left,
            top,
            text,
            text_style(size, color, TextAlign::Left),
        ));
        // Drawn hidden too: the static half is hashed in segments between
        // the dynamic draws, so one coming and going would move its key.
        draws.push(kept_dynamic(Draw::rect(
            left + state.field.cursor_x,
            top,
            geometry.scale.px(CURSOR_W),
            line_h,
            cursor,
        )));
        let mut children = vec![Node::Canvas {
            props: PropsData {
                flex: 1.0,
                ..PropsData::default()
            },
            touch_key: Some(FIELD_KEY.to_owned()),
            draws,
        }];
        if let Some(side) = geometry.show_w {
            children.push(self.show_button(state, side, geometry));
        }
        Node::Row(
            PropsData {
                background: input.bg,
                border_radius: geometry.scale.px(6.0),
                height: geometry.field.h,
                ..PropsData::default()
            },
            children,
        )
    }

    /// The eye at a masked field's end: open while the text
    /// is masked, to show it, and struck through while it shows.
    fn show_button(&self, state: &KeyboardState, side: f32, geometry: &Geometry) -> Node {
        let icon_size = geometry.scale.px(28.0);
        let icon = if state.masking() {
            self.icons.show
        } else {
            self.icons.hide
        };
        Node::Canvas {
            props: PropsData {
                width: side,
                height: side,
                ..PropsData::default()
            },
            touch_key: Some(SHOW_KEY.to_owned()),
            draws: vec![
                Draw::svg_id(
                    (side - icon_size) / 2.0,
                    (side - icon_size) / 2.0,
                    icon_size,
                    icon_size,
                    icon,
                    self.theme.input.fg,
                )
                .with_anti_alias(),
            ],
        }
    }

    /// A teardrop in the cursor's colour, its point
    /// at the cursor's foot, while the cursor is in view.
    ///
    /// Its touch region is a square as tall
    /// as the field, which holds the whole drop.
    pub(super) fn thumb(&self, state: &KeyboardState, geometry: &Geometry) -> Option<Node> {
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

    /// Measure what changed of the bar since the last frame,
    /// and once the text or cursor moves, scroll just far enough to show the cursor.
    #[expect(
        clippy::float_cmp,
        reason = "sizes the geometry derives the same way every frame, so any change is a real one"
    )]
    pub(super) fn measure_field(&self, state: &mut KeyboardState, renderer: &mut dyn Renderer) {
        let font_size = self.geometry(state).font_size;
        let mut width = |text: &str, size: f32| text_width(renderer, text, size);
        let rescaled = state.field.font_size != Some(font_size);
        let label_size = Scale::new(self.height).px(BUTTON_FONT);
        if rescaled {
            state.field.font_size = Some(font_size);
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
        // What the field draws, so a masked one is measured by its masks.
        let shown = state.shown_text().into_owned();
        let shown_cursor = state.shown_index(state.cursor);
        #[expect(clippy::string_slice, reason = "cursor tracks char boundaries")]
        let before = &shown[..shown_cursor];
        let multi_tap_at = state.multi_tap.map(|tap| state.shown_index(tap.at));
        if !rescaled
            && state.field.before == before
            && state.field.text_len == shown.len()
            && state.field.view_w == view_w
            && state.field.multi_tap_at == multi_tap_at
        {
            return;
        }
        #[expect(
            clippy::string_slice,
            reason = "`at` is a char boundary of the shown text"
        )]
        let multi_tap_x = multi_tap_at.map_or(0.0, |at| width(&shown[..at], font_size));
        let cursor_x = width(before, font_size);
        let text_w = if shown_cursor == shown.len() {
            cursor_x
        } else {
            width(&shown, font_size)
        };
        let field = &mut state.field;
        before.clone_into(&mut field.before);
        field.text_len = shown.len();
        field.view_w = view_w;
        field.cursor_x = cursor_x;
        field.text_w = text_w;
        field.multi_tap_at = multi_tap_at;
        field.multi_tap_x = multi_tap_x;
        field.scroll = field
            .scroll
            .min(cursor_x)
            .min((text_w - view_w).max(0.0))
            .max(cursor_x - view_w)
            .max(0.0);
    }

    /// Pan the field under a finger dragged past [`TAP_SLOP`],
    /// or put the cursor where a finger that stayed within it lifted.
    pub(super) fn field_touch(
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
            let Some(&(down_x, _)) = stroke.path.first() else {
                continue;
            };
            let mut drag = carried
                .take()
                .filter(|_| !stroke.began)
                .unwrap_or(FieldDrag::at(down_x));
            for &(x, _) in &stroke.path {
                if (x - drag.start_x).abs() > slop {
                    drag.gesture = FieldGesture::Pan;
                }
                if drag.gesture == FieldGesture::Pan {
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
                StrokeEnd::LiftedOn if drag.gesture == FieldGesture::Tap => {
                    let x = drag.last_x - geometry.scale.px(FIELD_PAD) + state.field.scroll;
                    let at = nearest_boundary(&state.shown_text(), x, |prefix| {
                        text_width(renderer, prefix, geometry.font_size)
                    });
                    state.place_cursor(state.text_index(at));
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
    pub(super) fn thumb_touch(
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
            let (Some(down), Some(last)) = (stroke.path.first(), stroke.path.last()) else {
                continue;
            };
            let on_screen = |&(x, _): &(f32, f32)| stroke.bounds.x + x;
            let drag = thumb.drag.filter(|_| !stroke.began).unwrap_or(ThumbDrag {
                down_x: on_screen(down),
                cursor_x: state.field.cursor_x,
            });
            let x = drag.cursor_x + on_screen(last) - drag.down_x;
            let at = nearest_boundary(&state.shown_text(), x, |prefix| {
                text_width(renderer, prefix, font_size)
            });
            state.place_cursor(state.text_index(at));
            state.thumb = Some(Thumb {
                touched_ms: state.monotonic_ms,
                drag: (stroke.end == StrokeEnd::Held).then_some(drag),
            });
        }
    }
}

/// The character boundary of `text` nearest `x` along it,
/// found by a binary search over measured prefixes.
#[expect(
    clippy::string_slice,
    reason = "only character boundaries are sliced at"
)]
pub(super) fn nearest_boundary(text: &str, x: f32, mut width: impl FnMut(&str) -> f32) -> usize {
    let boundaries: Vec<usize> = text
        .grapheme_indices(true)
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
