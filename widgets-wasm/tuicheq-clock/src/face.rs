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

//! The view: a moment, a viewport and the operator's params, as a tree of
//! one canvas per character, so a tick re-draws only the digits that changed.

use bmc_wasm_sdk::format::local_unix_secs_or_system;
use bmc_wasm_sdk::system::TimeFormat;
use bmc_wasm_sdk::*;

use crate::layout::{Arrangement, Layout};
use crate::manifest_params::{DigitColor, Params};

/// A moment, the viewport it is drawn into and the operator's params.
#[derive(Clone, Debug)]
pub struct ViewData {
    pub now: SystemTime,
    pub viewport: WidgetViewport,
    pub params: Params,
}

/// The numerals' colour, and the dimmed one a blinking colon drops to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub digits: Color,
    pub colon_off: Color,
}

#[must_use]
pub fn palette(color: DigitColor, night_mode: bool) -> Palette {
    let (digits, colon_off) = if night_mode {
        // Night mode is red everywhere on the Deck, whatever the choice.
        (0xB0_2A_2C, 0x2A_0A_0A)
    } else {
        match color {
            DigitColor::White => (0xFF_FF_FF, 0x33_33_33),
            DigitColor::Orange => (0xFF_8A_1F, 0x3A_22_0A),
            DigitColor::Red => (0xF9_53_55, 0x3A_14_14),
            DigitColor::Green => (0x4C_E0_7A, 0x12_33_1C),
            DigitColor::Cyan => (0x3D_D8_F0, 0x0E_31_37),
        }
    };
    Palette {
        digits: Color::from_hex(digits),
        colon_off: Color::from_hex(colon_off),
    }
}

/// The characters the face shows: each `None` is a blanked cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub hours: [Option<char>; 2],
    pub minutes: [Option<char>; 2],
    pub seconds: [Option<char>; 2],
    /// Whether the colons are lit this second.
    pub colon_lit: bool,
}

impl Reading {
    /// `local_secs` is seconds since the epoch, already shifted to local time.
    #[must_use]
    pub fn at(local_secs: i64, hour12: bool, blink: bool) -> Self {
        let of_day = local_secs.rem_euclid(86_400);
        let (h, m, s) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
        let h = if hour12 { (h + 11) % 12 + 1 } else { h };
        let pair = |v: i64| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "v is a clock field in 0..60"
            )]
            let v = v as u32;
            [char::from_digit(v / 10, 10), char::from_digit(v % 10, 10)]
        };
        let mut hours = pair(h);
        // A 12-hour face blanks the leading zero, as a bedside clock does.
        if hour12 && h < 10 {
            hours[0] = None;
        }
        Self {
            hours,
            minutes: pair(m),
            seconds: pair(s),
            colon_lit: !blink || s % 2 == 0,
        }
    }
}

/// The face `view`'s viewport draws, at `view`'s moment.
#[must_use]
pub fn clock_view(view: &ViewData) -> Node {
    let system = system::current();
    let tz = view
        .params
        .timezone_override
        .as_deref()
        .map(Tz::from_runtime);
    let local = local_unix_secs_or_system(&view.now, tz.as_ref());
    let hour12 = matches!(system.time_format(), Some(TimeFormat::Hour12));
    let reading = Reading::at(local, hour12, view.params.blink_separator);
    let palette = palette(
        view.params.digit_color,
        system.night_mode().unwrap_or(false),
    );
    let layout = Layout::for_viewport(
        view.viewport.width,
        view.viewport.height,
        view.params.show_seconds,
    );
    face(view.viewport, &layout, &reading, palette)
}

/// The tree for `reading` arranged by `layout`.
#[must_use]
pub fn face(
    viewport: WidgetViewport,
    layout: &Layout,
    reading: &Reading,
    palette: Palette,
) -> Node {
    let cell = |ch: Option<char>, w: u32, color: Color| {
        let style = style!(
            size: layout.font_size,
            weight: FontWeight::BOLD,
            family: FontFamily::DeckSans,
            color: color,
            line_height: 1.0,
        );
        let draws = ch.map(|c| Draw::text(0.0, layout.text_y(), c.to_string(), style));
        canvas(
            props!(width: px(w), height: px(layout.row_h())),
            draws.into_iter().collect::<Vec<_>>(),
        )
    };
    let pair = |p: [Option<char>; 2]| {
        [
            cell(p[0], layout.digit_w(), palette.digits),
            cell(p[1], layout.digit_w(), palette.digits),
        ]
    };
    let colon_color = if reading.colon_lit {
        palette.digits
    } else {
        palette.colon_off
    };
    let colon = || cell(Some(':'), layout.colon_w(), colon_color);
    let gap = || {
        col(
            props!(height: px(layout.row_gap())),
            std::iter::empty::<Node>(),
        )
    };
    let rows: Vec<Node> = match layout.arrangement {
        Arrangement::Inline { seconds } => {
            let mut items: Vec<Node> = Vec::new();
            items.extend(pair(reading.hours));
            items.push(colon());
            items.extend(pair(reading.minutes));
            if seconds {
                items.push(colon());
                items.extend(pair(reading.seconds));
            }
            vec![row(props!(), items)]
        }
        Arrangement::Stacked { seconds } => {
            let mut rows = vec![
                row(props!(), pair(reading.hours)),
                gap(),
                row(props!(), pair(reading.minutes)),
            ];
            if seconds {
                rows.push(gap());
                rows.push(row(props!(), pair(reading.seconds)));
            }
            rows
        }
    };
    col(
        props!(
            width: px(viewport.width),
            height: px(viewport.height),
            justify_content: Justify::Center,
            cross_align: CrossAlign::Center,
        ),
        rows,
    )
}

#[expect(
    clippy::cast_precision_loss,
    reason = "viewport sizes are well within f32's exact range"
)]
fn px(v: u32) -> f32 {
    v as f32
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    /// 2026-09-15 13:05:09 UTC.
    const AFTERNOON: i64 = 1_789_477_509;

    #[wasm_test]
    fn reads_hours_minutes_and_seconds() {
        let r = Reading::at(AFTERNOON, false, false);
        assert_eq!(r.hours, [Some('1'), Some('3')]);
        assert_eq!(r.minutes, [Some('0'), Some('5')]);
        assert_eq!(r.seconds, [Some('0'), Some('9')]);
        assert!(r.colon_lit);
    }

    #[wasm_test]
    fn twelve_hour_blanks_the_leading_zero() {
        let r = Reading::at(AFTERNOON, true, false);
        assert_eq!(r.hours, [None, Some('1')]);
        let midnight = Reading::at(AFTERNOON - 13 * 3600, true, false);
        assert_eq!(midnight.hours, [Some('1'), Some('2')]);
    }

    #[wasm_test]
    fn blinking_colon_dims_on_odd_seconds() {
        assert!(!Reading::at(AFTERNOON, false, true).colon_lit);
        assert!(Reading::at(AFTERNOON + 1, false, true).colon_lit);
    }

    fn canvases(node: &Node) -> usize {
        match node {
            Node::Column(_, children) | Node::Row(_, children) => {
                children.iter().map(canvases).sum()
            }
            Node::Canvas { .. } => 1,
            _ => 0,
        }
    }

    #[wasm_test]
    fn one_canvas_per_character() {
        let reading = Reading::at(AFTERNOON, false, false);
        let pal = palette(DigitColor::White, false);
        let count = |width, height, seconds| {
            let vp = WidgetViewport {
                width,
                height,
                shape: ViewportShape::Rectangular,
            };
            canvases(&face(
                vp,
                &Layout::for_viewport(width, height, seconds),
                &reading,
                pal,
            ))
        };
        assert_eq!(count(1280, 480, true), 8);
        assert_eq!(count(638, 238, false), 5);
        assert_eq!(count(317, 238, true), 4);
        assert_eq!(count(638, 480, true), 6);
    }
}
