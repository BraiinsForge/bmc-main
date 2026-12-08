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

//! A held key's long press, and the bars of characters
//! it and a pending phone pad letter raise over their keys.

use bmc_render::interaction::StrokeEnd;
use bmc_render::ui::{Draw, Node, PropsData, TextAlign};

use super::{
    FRect, Geometry, KeyboardInput, KeyboardTree, LONG_PRESS_MS, LongPressState, POPUP_PAD_RATIO,
    PlacedKey, Scale, TAP_SLOP, key_id, phone_key_case, placed, text_style,
};
use crate::layout::{Key, KeyCode, LayerId};
use crate::sound::AudioSink;
use crate::{Case, KeyboardState};

impl KeyboardTree<'_> {
    /// The long-press bar of alternate characters, while it is up.
    pub(super) fn popup(&self, state: &KeyboardState) -> Option<Node> {
        let LongPressState::Active {
            popup,
            selected,
            layout,
            ..
        } = &state.long_press
        else {
            return None;
        };
        Some(self.character_bar(popup, *selected, *layout))
    }

    /// The bar of the pending phone pad letter's cycle over
    /// its key, the letter shown lit, until it is typed
    /// for good or a long press opens its own bar.
    pub(super) fn multi_tap_bar(
        &self,
        state: &KeyboardState,
        keys: &[PlacedKey<'_>],
        geometry: &Geometry,
    ) -> Option<Node> {
        let tap = state.multi_tap?;
        if matches!(state.long_press, LongPressState::Active { .. }) {
            return None;
        }
        let key = keys
            .iter()
            .find(|placed| placed.key.code == KeyCode::MultiTap(tap.digit()))?;
        let (cycle, step) = tap.cycle();
        let layout = bar_over(
            cycle.chars().count(),
            key.rect,
            geometry.scale,
            (self.width, self.height),
        );
        Some(self.character_bar(&cycle, Some(step), layout))
    }

    /// A rounded, outlined bar of `characters` in square cells
    /// wrapped onto rows, the `selected` one lit.
    pub(super) fn character_bar(
        &self,
        characters: &str,
        selected: Option<usize>,
        layout: BarLayout,
    ) -> Node {
        let BarLayout {
            bar, cell_w, cols, ..
        } = layout;
        let pad = cell_w * POPUP_PAD_RATIO;
        let size = cell_w * 0.55;
        let style = self.theme.popup;
        let mut draws = Vec::new();
        for (i, ch) in characters.chars().enumerate() {
            #[expect(clippy::cast_precision_loss, reason = "a bar holds a few characters")]
            let (cell_x, cell_y) = (
                pad + (i % cols) as f32 * cell_w,
                pad + layout.screen_row(i.div_euclid(cols)) as f32 * cell_w,
            );
            let fg = if selected == Some(i) {
                draws.push(Draw::circle(
                    cell_x + cell_w / 2.0,
                    cell_y + cell_w / 2.0,
                    cell_w * 0.41,
                    style.selected_bg,
                ));
                style.selected_fg
            } else {
                style.fg
            };
            draws.push(Draw::text(
                cell_x + cell_w / 2.0,
                cell_y + (cell_w - size * 1.3) / 2.0,
                ch.to_string(),
                text_style(size, fg, TextAlign::Center),
            ));
        }
        Node::Column(
            PropsData {
                background: style.bg,
                // One row's height, so a wrapped bar
                // keeps the single row's rounding.
                border_radius: cell_w / 2.0 + pad,
                border_width: 1.0,
                border_color: style.outline,
                ..placed(bar)
            },
            vec![Node::Canvas {
                props: PropsData {
                    flex: 1.0,
                    ..PropsData::default()
                },
                touch_key: None,
                draws,
            }],
        )
    }

    pub(super) fn long_press(
        &self,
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
        let finger = held_key
            .zip(input.held)
            .map(|(placed, (_, hit))| (placed.rect.x + hit.x, placed.rect.y + hit.y));
        // The stroke carried in from an earlier frame is the one holding any bar up.
        // Its end closes the bar, typing the selection only on a lift.
        let bar_finger_ended = input
            .strokes
            .iter()
            .find(|stroke| !stroke.began)
            .map(|stroke| stroke.end)
            .filter(|&end| end != StrokeEnd::Held);
        if let Some(end) = bar_finger_ended
            && let Some(ch) = state.long_press.close_bar()
            && end != StrokeEnd::Cancelled
        {
            state.insert_char(ch);
            crate::sound::play(audio, crate::KeySound::Standard);
        }
        // A key slid onto starts its own wait at once:
        // no frame follows a held finger to start it later.
        let wait_on = |state: &KeyboardState, placed: &PlacedKey<'_>| {
            let popup = self.alternates(state, placed.key);
            if popup.is_empty() {
                LongPressState::Idle
            } else {
                LongPressState::Waiting {
                    row: placed.row,
                    col: placed.col,
                    start_ms: state.monotonic_ms,
                    popup,
                    key: placed.rect,
                }
            }
        };
        match (&state.long_press, held_key) {
            (LongPressState::Idle, Some(placed)) => state.long_press = wait_on(state, placed),
            (LongPressState::Waiting { row, col, .. }, Some(placed))
                if (placed.row, placed.col) != (*row, *col) =>
            {
                state.long_press = wait_on(state, placed);
            }
            (LongPressState::Waiting { .. }, None) => state.long_press = LongPressState::Idle,
            (LongPressState::Active { .. }, None) => {
                if let Some(ch) = state.long_press.close_bar() {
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
            ref popup,
            key,
            ..
        } = state.long_press
            && state.monotonic_ms.wrapping_sub(start_ms) >= LONG_PRESS_MS
            && let Some(at) = finger
        {
            state.long_press = popup_bar(
                popup.clone(),
                key,
                at,
                geometry.scale,
                (self.width, self.height),
            );
        }
        if let LongPressState::Active {
            popup,
            selected,
            layout,
            still_at,
        } = &mut state.long_press
            && let Some((x, y)) = finger
        {
            let slop = geometry.scale.px(TAP_SLOP);
            if still_at.is_some_and(|(x0, y0)| (x - x0).hypot(y - y0) > slop) {
                *still_at = None;
            }
            if still_at.is_none() {
                *selected =
                    layout.index_at(x - layout.bar.x, y - layout.bar.y, popup.chars().count());
            }
        }
    }

    /// The characters `key`'s long press offers: its own alternates,
    /// or on a phone pad key, its letters, the alternates
    /// the layout's letter keys offer for them, and its symbols.
    fn alternates(&self, state: &KeyboardState, key: &Key) -> String {
        let KeyCode::MultiTap(digit) = key.code else {
            return key.popup.to_owned();
        };
        let case = phone_key_case(state, key.code);
        let letters: Vec<char> = digit
            .cycle()
            .chars()
            .filter(|ch| ch.is_alphabetic())
            .map(|ch| crate::cased(ch, case))
            .collect();
        let letter_keys = self
            .layout
            .active_rows(LayerId::Letters, case == Case::Upper);
        let mut offered: String = letters.iter().collect();
        for letter in &letters {
            let Some(letter_key) = letter_keys
                .iter()
                .flat_map(|row| row.iter())
                .find(|candidate| candidate.code == KeyCode::Char(*letter))
            else {
                continue;
            };
            for alternate in letter_key.popup.chars().filter(|&ch| is_cased_latin(ch)) {
                if !offered.contains(alternate) {
                    offered.push(alternate);
                }
            }
        }
        offered.push_str(digit.symbols());
        offered
    }

    /// How long until the held key's long press
    /// opens its bar, if one is waiting.
    #[must_use]
    pub(crate) fn long_press_due_in_ms(state: &KeyboardState) -> Option<u32> {
        match state.long_press {
            LongPressState::Waiting { start_ms, .. } => Some(crate::remaining_ms(
                LONG_PRESS_MS,
                start_ms,
                state.monotonic_ms,
            )),
            LongPressState::Idle | LongPressState::Active { .. } => None,
        }
    }
}

/// Whether `ch` is a Latin letter that has case, by Unicode block:
/// Basic Latin, the letters of Latin-1 Supplement,
/// Latin Extended-A and -B, and Latin Extended Additional.
fn is_cased_latin(ch: char) -> bool {
    let latin = ch.is_ascii_alphabetic()
        || ('\u{00C0}'..='\u{024F}').contains(&ch)
        || ('\u{1E00}'..='\u{1EFF}').contains(&ch);
    latin && (ch.is_lowercase() || ch.is_uppercase())
}

/// The bar of `popup`'s characters over `key`, or under it at the top,
/// its first character selected until the finger moves away from `at`.
pub(super) fn popup_bar(
    popup: String,
    key: FRect,
    at: (f32, f32),
    scale: Scale,
    size: (f32, f32),
) -> LongPressState {
    let layout = bar_over(popup.chars().count(), key, scale, size);
    LongPressState::Active {
        popup,
        selected: Some(0),
        layout,
        still_at: Some(at),
    }
}

/// Where a bar of characters sits, and how it lays them out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BarLayout {
    pub(crate) bar: FRect,
    /// One character's square cell,
    /// as wide as the key is tall.
    pub(crate) cell_w: f32,
    /// Characters a row, the rest
    /// wrapping onto further rows.
    pub(crate) cols: usize,
    pub(crate) rows: usize,
    pub(crate) fills: BarFill,
}

/// Which way a bar's rows fill, the full first row
/// always on the bar's side nearest its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarFill {
    /// Centred above its key, from the bottom row up.
    Upward,
    Downward,
}

impl BarLayout {
    /// The row on screen, counted from the top, that row `row`
    /// of the characters sits on, and back: the mapping is its own inverse.
    fn screen_row(self, row: usize) -> usize {
        match self.fills {
            BarFill::Upward => self.rows - 1 - row,
            BarFill::Downward => row,
        }
    }

    /// The character under a finger `x`, `y` from the bar's top-left
    /// corner, if the finger is over one of the `count` characters.
    /// Above or below the bar it picks from the nearest row,
    /// so a finger left on the key still slides along.
    pub(super) fn index_at(self, x: f32, y: f32, count: usize) -> Option<usize> {
        let pad = self.cell_w * POPUP_PAD_RATIO;
        let content = (self.bar.w - 2.0 * pad, self.bar.h - 2.0 * pad);
        let x = x - pad;
        if x < 0.0 || x >= content.0 {
            return None;
        }
        let y = (y - pad).clamp(0.0, (content.1 - 1.0).max(0.0));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a non-negative offset over a few cells"
        )]
        let (col, row) = ((x / self.cell_w) as usize, (y / self.cell_w) as usize);
        let index = self.screen_row(row.min(self.rows - 1)) * self.cols + col;
        (col < self.cols && index < count).then_some(index)
    }
}

/// Where a bar of `count` characters goes over `key` on a keyboard of `size`,
/// under the key where it has no room above, and from the top where it has none below.
/// Its cells keep their size and wrap onto rows where one row would not fit across.
pub(super) fn bar_over(
    count: usize,
    key: FRect,
    scale: Scale,
    (width, height): (f32, f32),
) -> BarLayout {
    let cell_w = key.h;
    let pad = cell_w * POPUP_PAD_RATIO;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a keyboard's width over a key's height, a handful of cells"
    )]
    let fit = ((width - 2.0 * pad) / cell_w).floor().max(1.0) as usize;
    let cols = count.clamp(1, fit);
    let rows = count.div_ceil(cols).max(1);
    #[expect(clippy::cast_precision_loss, reason = "a handful of cells")]
    let (w, h) = (
        cell_w * cols as f32 + 2.0 * pad,
        cell_w * rows as f32 + 2.0 * pad,
    );
    let gap = scale.px(4.0);
    let above = key.y - h - gap;
    let y = if above >= 0.0 {
        above
    } else {
        (key.y + key.h + gap).min(height - h).max(0.0)
    };
    BarLayout {
        bar: FRect {
            x: (key.x + key.w / 2.0 - w / 2.0).min(width - w).max(0.0),
            y,
            w,
            h,
        },
        cell_w,
        cols,
        rows,
        fills: if y + h / 2.0 < key.y + key.h / 2.0 {
            BarFill::Upward
        } else {
            BarFill::Downward
        },
    }
}
