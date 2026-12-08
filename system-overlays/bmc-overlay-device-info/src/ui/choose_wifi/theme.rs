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

//! Every size and colour of the Wi-Fi setup screen, one theme per panel.

use std::num::NonZeroUsize;

use bmc_render::ui::{
    BLACK, Color, GRAY_40, GRAY_60, GRAY_70, GRAY_80, GRAY_90, GRAY_100, RED_60, TextAlign,
    VIOLET_40, VIOLET_60, VIOLET_70, WHITE,
};

const FOUR_ROWS: NonZeroUsize = NonZeroUsize::new(4).expect("BUG: four is not zero");

#[derive(Debug, Clone, Copy)]
pub(super) enum Layout {
    /// The way in use beside a left rail.
    Rail { width: f32 },
    /// For a panel too narrow for a rail.
    Stacked,
}

impl Layout {
    /// For words outside the way in use.
    pub(super) fn align(self) -> TextAlign {
        match self {
            Self::Rail { .. } => TextAlign::Center,
            Self::Stacked => TextAlign::Left,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Theme {
    pub(super) layout: Layout,
    /// Networks on one page.
    pub(crate) rows: NonZeroUsize,
    pub(super) edge: f32,
    /// The height of the top line, a row and a chip.
    pub(super) control: f32,
    pub(super) band_gap: f32,
    pub(super) row_gap: f32,
    pub(super) row_inset: f32,
    pub(super) glyph: f32,
    pub(super) lock_glyph: f32,
    pub(super) chip_glyph: f32,
    pub(super) button_glyph: f32,
    pub(super) row_arrow: f32,
    pub(super) chevron: f32,
    pub(super) radius: f32,
    /// Added to the track's corners too, so the curves run parallel.
    pub(super) track_padding: f32,
    pub(super) segment: f32,
    pub(super) disc: f32,
    pub(super) disc_glyph: f32,
    /// Between a segment's disc and its label.
    pub(super) icon_gap: f32,
    pub(super) flow_size: u32,
    pub(super) title_size: u32,
    pub(super) row_text_size: u32,
    pub(super) segment_text_size: u32,
    pub(super) button_text_size: u32,
    /// Text is centred by its line box, which sets its capitals high,
    /// so a label in a control drops by this much.
    pub(super) label_drop: f32,
    pub(super) note_size: u32,
    pub(super) headline_size: u32,
    pub(super) label_size: u32,
    pub(super) value_size: u32,
    /// The code's plate, margin included.
    pub(super) qr: f32,
    /// The code's quiet zone, about four modules.
    pub(super) qr_quiet: f32,
    pub(super) qr_gap: f32,
    pub(super) group_gap: f32,
    pub(super) line_gap: f32,
    pub(super) tight_gap: f32,
    pub(super) dialog_width: f32,
    pub(super) dialog_icon: f32,
    /// The dialog reason's widest line.
    pub(super) dialog_measure: u32,
    pub(super) button_inset: f32,
    /// The form's labels end here,
    /// its values start a gap after.
    pub(super) form_label_column: f32,
    pub(super) form_row: f32,
    /// The form's and the picker's buttons.
    pub(super) form_action: f32,
}

impl Theme {
    /// The Deck's 1280 × 480 panel: four rows beside the rail.
    pub(crate) const WIDE: Self = Self {
        layout: Layout::Rail { width: 360.0 },
        rows: FOUR_ROWS,
        edge: 32.0,
        control: 64.0,
        band_gap: 20.0,
        row_gap: 10.0,
        row_inset: 24.0,
        glyph: 28.0,
        lock_glyph: 25.0,
        chip_glyph: 27.0,
        button_glyph: 20.0,
        row_arrow: 20.0,
        chevron: 26.0,
        radius: 12.0,
        track_padding: 6.0,
        segment: 104.0,
        disc: 52.0,
        disc_glyph: 26.0,
        icon_gap: 10.0,
        flow_size: 32,
        title_size: 26,
        row_text_size: 28,
        segment_text_size: 24,
        button_text_size: 24,
        label_drop: 2.0,
        note_size: 18,
        headline_size: 30,
        label_size: 24,
        value_size: 36,
        qr: 260.0,
        qr_quiet: 28.0,
        qr_gap: 40.0,
        group_gap: 28.0,
        line_gap: 6.0,
        tight_gap: 2.0,
        dialog_width: 760.0,
        dialog_icon: 80.0,
        dialog_measure: 520,
        button_inset: 18.0,
        form_label_column: 300.0,
        form_row: 64.0,
        form_action: 64.0,
    };
    /// A 480 × 320 panel: four rows under the switch.
    pub(crate) const COMPACT: Self = Self {
        layout: Layout::Stacked,
        rows: FOUR_ROWS,
        edge: 8.0,
        control: 34.0,
        band_gap: 10.0,
        row_gap: 4.0,
        row_inset: 12.0,
        glyph: 16.0,
        lock_glyph: 14.0,
        chip_glyph: 14.0,
        button_glyph: 14.0,
        row_arrow: 11.0,
        chevron: 14.0,
        radius: 8.0,
        track_padding: 3.0,
        segment: 34.0,
        disc: 24.0,
        disc_glyph: 13.0,
        icon_gap: 8.0,
        flow_size: 20,
        title_size: 20,
        row_text_size: 14,
        segment_text_size: 13,
        button_text_size: 16,
        label_drop: 1.5,
        note_size: 10,
        headline_size: 15,
        label_size: 12,
        value_size: 16,
        qr: 180.0,
        qr_quiet: 16.0,
        qr_gap: 20.0,
        group_gap: 20.0,
        line_gap: 5.0,
        tight_gap: 1.0,
        dialog_width: 400.0,
        dialog_icon: 40.0,
        dialog_measure: 260,
        button_inset: 16.0,
        form_label_column: 120.0,
        form_row: 44.0,
        form_action: 48.0,
    };

    /// Kept by a short last page too, so the pager stays put.
    #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
    pub(super) fn page_height(self) -> f32 {
        let rows = self.rows.get() as f32;
        rows * self.control + (rows - 1.0) * self.row_gap
    }
}

pub(super) const BACKGROUND: Color = BLACK;
pub(super) const INK: Color = WHITE;
pub(super) const CONTROL_FILL: Color = GRAY_90;
pub(super) const CONTROL_PRESSED: Color = GRAY_70;
pub(super) const SEGMENT_SHOWN: Color = VIOLET_60;
pub(super) const PRIMARY: Color = VIOLET_60;
pub(super) const PRIMARY_PRESSED: Color = VIOLET_70;
pub(super) const SEGMENT_SHOWN_INK: Color = WHITE;
pub(super) const SEGMENT_OTHER_INK: Color = GRAY_40;
pub(super) const SEGMENT_OTHER_DISC: Color = GRAY_80;
pub(super) const SEGMENT_WAITING_INK: Color = GRAY_60;
pub(super) const PLACEHOLDER: Color = GRAY_80;
/// Barely off black, so an empty row reads as room, not loading.
pub(super) const GHOST_ROW: Color = GRAY_100;
pub(super) const QUIET_INK: Color = GRAY_40;
pub(super) const VALUE_INK: Color = VIOLET_40;
pub(super) const DEAD_ARROW_ALPHA: f32 = 0.3;
/// Dims the list rather than hiding it.
pub(super) const DIALOG_BACKDROP: Color = BLACK.with_alpha(0.75);
pub(super) const DIALOG_FILL: Color = GRAY_100;
/// The error icon's red.
pub(super) const ERROR_EDGE: Color = RED_60;
/// Dark on light, as scanners expect.
pub(super) const QR_DARK: Color = BLACK;
pub(super) const QR_LIGHT: Color = WHITE;
