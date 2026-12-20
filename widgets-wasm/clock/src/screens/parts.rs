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

//! The parts every face shares: palette, tz helpers,
//! numeric utilities and the typography-knob mapping.

pub(crate) use bmc_wasm_sdk::format::{
    TzLabel, push_tz_caption, push_utc_offset, resolve_tz_for_label,
};
use bmc_wasm_sdk::*;

use crate::manifest_params::NumbersFontStyle;

// ── Palette ────────────────────────────────────────────────────────────
// One set of colours per render mode (day / night).

#[derive(Clone, Copy)]
pub(crate) struct ClockPalette {
    /// Most prominent foreground: digital time text, hour
    /// and minute hands. White in day, red in night.
    pub(crate) primary: Color,
    /// Second-hand accent (orange in day, red in night).
    pub(crate) second_hand: Color,
    /// Subdued text: header date/timezone, the day period.
    pub(crate) text: Color,
    /// Date-window day-number text and 1px border ring.
    pub(crate) date_window: Color,
    /// Alarm-bell glyph + adjacent alarm time text.
    pub(crate) alarm_bell: Color,
    /// Dial small ticks (between the big numeral positions).
    pub(crate) tick_small: Color,
    /// Dial big ticks at 12 / 3 / 6 / 9 positions.
    pub(crate) tick_large: Color,
    /// Dial outer rim ring.
    pub(crate) dial_rim: Color,
    /// Centre-circle stack — bigger white disc behind the hands.
    pub(crate) centre_white: Color,
    /// Centre-circle stack — orange pivot dot under the second hand.
    pub(crate) centre_orange: Color,
    /// Centre-circle stack — outer stroke ring.
    pub(crate) centre_stroke: Color,
}

const PALETTE_DAY: ClockPalette = ClockPalette {
    primary: WHITE,
    second_hand: ORANGE_40,
    text: GRAY_60,
    date_window: GRAY_60,
    alarm_bell: GRAY_60,
    tick_small: GRAY_70,
    tick_large: WHITE,
    dial_rim: GRAY_80,
    centre_white: WHITE,
    centre_orange: ORANGE_40,
    centre_stroke: GRAY_60,
};

const PALETTE_NIGHT: ClockPalette = ClockPalette {
    primary: RED_50,
    second_hand: RED_50,
    text: RED_50,
    date_window: RED_50,
    alarm_bell: RED_50,
    tick_small: RED_80,
    tick_large: RED_50,
    dial_rim: RED_100,
    centre_white: RED_50,
    centre_orange: RED_50,
    centre_stroke: RED_60,
};

pub(crate) fn clock_palette(night_mode: bool) -> ClockPalette {
    if night_mode {
        PALETTE_NIGHT
    } else {
        PALETTE_DAY
    }
}

// ── Timezone helpers ───────────────────────────────────────────────────

/// The offset the hands and digits project through: the resolved zone's,
/// or the system one's where the requested zone is unknown.
pub(crate) fn tz_offset(label: &TzLabel) -> i32 {
    match label {
        TzLabel::Resolved { offset_secs, .. } => *offset_secs,
        TzLabel::Unknown {
            system_offset_secs, ..
        } => *system_offset_secs,
    }
}

/// Apply a precomputed UTC offset to `now.unix_secs` and decompose
/// to wall-clock fields. The caller is responsible for resolving
/// the offset once per `render()` (see `resolve_tz_for_label`).
pub(crate) fn local_or_system(now: SystemTime, offset_secs: i32) -> LocalDateTime {
    SystemTime {
        unix_secs: now.unix_secs + i64::from(offset_secs),
    }
    .utc()
}

// ── Numeric helpers ────────────────────────────────────────────────────

pub(crate) fn f32_from_u32(value: u32) -> f32 {
    f32::from(u16::try_from(value).expect("BUG: widget dimensions and font sizes fit in u16"))
}

// ── Typography ─────────────────────────────────────────────────────────

pub(crate) fn font_weight(style: NumbersFontStyle) -> FontWeight {
    match style {
        NumbersFontStyle::Regular => FontWeight::REGULAR,
        NumbersFontStyle::SemiBold => FontWeight::SEMIBOLD,
        NumbersFontStyle::Bold => FontWeight::BOLD,
    }
}

pub(crate) const fn time_font_family() -> FontFamily {
    FontFamily::DeckSans
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    #[wasm_test]
    fn time_text_uses_deck_sans_family() {
        assert_eq!(time_font_family(), FontFamily::DeckSans);
    }
}
