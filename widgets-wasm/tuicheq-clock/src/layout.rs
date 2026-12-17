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

//! How big the numerals get and how they are arranged. All pure arithmetic on
//! the font's metrics, so it is tested without a renderer.
//!
//! A real typeface keeps its proportions, so the numerals fill a viewport in
//! one direction and are centred in the other. Each viewport takes whichever
//! arrangement gives the largest numerals:
//!
//! - **Inline**: `HH:MM` or `HH:MM:SS` in one row — wins on wide viewports
//!   (medium 2×1, fullscreen), where it spans the width.
//! - **Stacked**: hours over minutes (over seconds) — wins on boxy ones
//!   (small 1×1, large 2×2), where each row fills its share of the height.
//!
//! The small size never shows seconds: three rows there would be too small
//! to read from across a room.

use bmc_wasm_sdk::SizeVariant;

/// Braiins Deck Sans Bold, in em: every digit advances the same width
/// (tabular figures), and the colon is narrower.
pub const DIGIT_ADVANCE: f32 = 0.6;
pub const COLON_ADVANCE: f32 = 0.33;
/// Height of a digit's ink — the cap height, plus a hair for the overshoot
/// of round digits.
pub const FIGURE_HEIGHT: f32 = 0.71;
/// Top of a digit's ink below the top of a 1.0 line box: the typo ascender
/// (0.78) less the cap height (0.698).
pub const FIGURE_TOP: f32 = 0.08;

/// Slack above and below a row's ink, in em, so a rounding or hinting
/// difference never clips a digit at its canvas edge.
pub const CELL_SLACK: f32 = 0.02;

/// Edge padding, as a share of the viewport's shorter side.
const EDGE: f32 = 0.05;
/// Space between stacked rows, as a share of the font size.
const ROW_GAP: f32 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    /// One row: hours, minutes and, with `seconds`, seconds, colon-separated.
    Inline { seconds: bool },
    /// Hours over minutes and, with `seconds`, over seconds.
    Stacked { seconds: bool },
}

impl Arrangement {
    #[must_use]
    pub const fn rows(self) -> u32 {
        match self {
            Self::Inline { .. } => 1,
            Self::Stacked { seconds: false } => 2,
            Self::Stacked { seconds: true } => 3,
        }
    }

    /// Width of the widest row, in em.
    fn width_em(self) -> f32 {
        match self {
            Self::Inline { seconds: false } => 4.0 * DIGIT_ADVANCE + COLON_ADVANCE,
            Self::Inline { seconds: true } => 6.0 * DIGIT_ADVANCE + 2.0 * COLON_ADVANCE,
            Self::Stacked { .. } => 2.0 * DIGIT_ADVANCE,
        }
    }

    /// Height of all rows' ink plus the gaps between them, in em.
    #[expect(clippy::cast_precision_loss, reason = "at most three rows")]
    fn height_em(self) -> f32 {
        let rows = self.rows() as f32;
        rows * (FIGURE_HEIGHT + 2.0 * CELL_SLACK) + (rows - 1.0) * ROW_GAP
    }

    /// The largest font size at which this arrangement fits `w × h`.
    fn fit(self, w: f32, h: f32) -> f32 {
        (w / self.width_em()).min(h / self.height_em())
    }
}

/// The arrangement and font size for one viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub arrangement: Arrangement,
    /// Font size in px, whole so glyphs rasterise the same every tick.
    pub font_size: u32,
}

impl Layout {
    #[must_use]
    pub fn for_viewport(width: u32, height: u32, show_seconds: bool) -> Self {
        let edge = px(width.min(height)) * EDGE;
        let (w, h) = (px(width) - 2.0 * edge, px(height) - 2.0 * edge);
        let seconds = show_seconds && SizeVariant::closest(width, height) != SizeVariant::Small;
        let inline = Arrangement::Inline { seconds };
        let stacked = Arrangement::Stacked { seconds };
        let arrangement = if stacked.fit(w, h) > inline.fit(w, h) {
            stacked
        } else {
            inline
        };
        Self {
            arrangement,
            font_size: floor_px(arrangement.fit(w, h)),
        }
    }

    #[must_use]
    pub fn size(&self) -> f32 {
        px(self.font_size)
    }

    /// Width of one digit's cell.
    #[must_use]
    pub fn digit_w(&self) -> u32 {
        round_px(self.size() * DIGIT_ADVANCE)
    }

    /// Width of a colon's cell.
    #[must_use]
    pub fn colon_w(&self) -> u32 {
        round_px(self.size() * COLON_ADVANCE)
    }

    /// Height of one row's cells: the digits' ink plus its slack.
    #[must_use]
    pub fn row_h(&self) -> u32 {
        round_px(self.size() * (FIGURE_HEIGHT + 2.0 * CELL_SLACK))
    }

    #[must_use]
    pub fn row_gap(&self) -> u32 {
        round_px(self.size() * ROW_GAP)
    }

    /// Where to put a line box's top so a digit's ink starts one slack below
    /// a cell's top. The renderer (cosmic-text) puts a 1.0 line box's baseline
    /// at the font's typo ascender, as the font sets `USE_TYPO_METRICS`.
    #[must_use]
    pub fn text_y(&self) -> f32 {
        -self.size() * (FIGURE_TOP - CELL_SLACK)
    }

    /// Total width and height the numerals take.
    #[must_use]
    pub fn content(&self) -> (u32, u32) {
        let w = match self.arrangement {
            Arrangement::Inline { seconds } => {
                let pairs = if seconds { 3 } else { 2 };
                pairs * 2 * self.digit_w() + (pairs - 1) * self.colon_w()
            }
            Arrangement::Stacked { .. } => 2 * self.digit_w(),
        };
        let rows = self.arrangement.rows();
        (w, rows * self.row_h() + (rows - 1) * self.row_gap())
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "viewport sizes are well within f32's exact range"
)]
fn px(v: u32) -> f32 {
    v as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative pixel sizes no larger than the viewport"
)]
fn floor_px(v: f32) -> u32 {
    v.max(1.0).floor() as u32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative pixel sizes no larger than the viewport"
)]
fn round_px(v: f32) -> u32 {
    v.max(0.0).round() as u32
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    const SMALL: (u32, u32) = (317, 238);
    const MEDIUM: (u32, u32) = (638, 238);
    const LARGE: (u32, u32) = (638, 480);
    const FULL: (u32, u32) = (1280, 480);

    fn layout((w, h): (u32, u32), seconds: bool) -> Layout {
        Layout::for_viewport(w, h, seconds)
    }

    #[wasm_test]
    fn small_stacks_hours_over_minutes_and_drops_seconds() {
        for seconds in [false, true] {
            assert_eq!(
                layout(SMALL, seconds).arrangement,
                Arrangement::Stacked { seconds: false }
            );
        }
    }

    #[wasm_test]
    fn wide_viewports_run_in_one_row() {
        for vp in [MEDIUM, FULL] {
            assert_eq!(
                layout(vp, true).arrangement,
                Arrangement::Inline { seconds: true }
            );
            assert_eq!(
                layout(vp, false).arrangement,
                Arrangement::Inline { seconds: false }
            );
        }
    }

    #[wasm_test]
    fn large_stacks_since_one_row_would_leave_it_mostly_empty() {
        assert_eq!(
            layout(LARGE, true).arrangement,
            Arrangement::Stacked { seconds: true }
        );
        assert_eq!(
            layout(LARGE, false).arrangement,
            Arrangement::Stacked { seconds: false }
        );
    }

    #[wasm_test]
    fn numerals_fit_and_fill_one_direction() {
        let viewports = [SMALL, MEDIUM, LARGE, FULL, (320, 240), (480, 320)];
        for (w, h) in viewports {
            for seconds in [false, true] {
                let l = layout((w, h), seconds);
                let edge = round_px(px(w.min(h)) * EDGE);
                let (cw, ch) = l.content();
                let (aw, ah) = (w - 2 * edge, h - 2 * edge);
                assert!(cw <= aw + 2 && ch <= ah + 2, "{w}x{h} overflows: {l:?}");
                // Within a few percent of the padded width or height.
                assert!(
                    cw * 100 >= aw * 95 || ch * 100 >= ah * 95,
                    "{w}x{h} underfills: {l:?}"
                );
            }
        }
    }
}
