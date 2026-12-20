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

//! The next alarm as a clock face shows it:
//! a bell beside the time it rings at.

use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::system::NextAlarmView;
use bmc_wasm_sdk::*;

const BELL: Svg = include_svg!("assets/alarm-bell.svg");

const GAP: f32 = 8.0;

/// How far the bell sits above the digits' centre,
/// as a share of its size.
const BELL_LIFT: f32 = 0.08;

/// Where a face anchors the alarm row,
/// on the line its centre sits on.
#[derive(Clone, Copy, Debug)]
pub enum AlarmAnchor {
    /// The bell's left edge sits at x.
    LeftX(f32),
    /// The time's right edge sits at x.
    RightX(f32),
}

/// The next alarm as a row of `size`, the font size.
/// `None` when no alarm is set.
#[must_use]
pub fn alarm_row(size: f32, weight: FontWeight, color: Color) -> Option<Node> {
    let snapshot = system::current();
    let alarm = snapshot.next_alarm()?;
    Some(bell_and_time(
        assets::ensure_registered(&BELL),
        format_alarm_time(alarm),
        size,
        weight,
        color,
    ))
}

/// Alarms are system-wide (the deck wakes at the operator-set time),
/// so the row reads the system zone, never one the widget is set to.
fn format_alarm_time(alarm: NextAlarmView<'_>) -> String {
    let fire_at = SystemTime {
        unix_secs: alarm.fire_at_utc_ms / 1000,
    };
    fire_at
        .format_time(None, TimePrecision::Minute)
        .unwrap_or_default()
}

/// The `bell` and the alarm's written `time` in a row
/// the host lays out, so the time's length needs no measuring.
/// Both take `size`, the font size, so they share a line box.
fn bell_and_time(
    bell: Option<SvgId>,
    time: impl Into<String>,
    size: f32,
    weight: FontWeight,
    color: Color,
) -> Node {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "size is a positive widget-pixel value well under u32 max"
    )]
    let font_size = size as u32;
    let bell = canvas(
        props!(width: size, height: size),
        [Draw::svg_id(0.0, 0.0, size, size, bell, color).with_anti_alias()],
    );
    // Optical compensation: the bell's visual mass sits
    // below its viewBox centre (cy=13/24),
    // and digit glyphs sit above their line box's centre,
    // so geometric centring leaves the bell visibly lower than the digits.
    // A filler under it, twice the lift, raises it by the lift once centred.
    let filler = col(props!(height: 2.0 * size * BELL_LIFT), Vec::<Node>::new());
    let bell = col(props!(), [bell, filler]);
    let time = text(
        time,
        style!(
            size: font_size,
            weight: weight,
            color: color,
            family: FontFamily::DeckSans,
            line_height: 1.0,
        ),
    );
    row(
        props!(gap: GAP, cross_align: CrossAlign::Center),
        [bell, time],
    )
}

/// An [`alarm_row`] of `size` laid over a face: a cell
/// centred on `y`, with the row against its edge at `anchor`.
#[must_use]
pub fn alarm_cell(anchor: AlarmAnchor, y: f32, viewport_w: f32, size: f32, row: Node) -> Node {
    let (inset_left, width, align) = match anchor {
        AlarmAnchor::LeftX(x) => (x, viewport_w - x, CrossAlign::Start),
        AlarmAnchor::RightX(x) => (0.0, x, CrossAlign::End),
    };
    // As tall as the bell's column, lift filler included:
    // the row's tallest child.
    let height = size * (1.0 + 2.0 * BELL_LIFT);
    col(
        props!(
            inset_left: inset_left,
            inset_top: y - height / 2.0,
            width: width,
            height: height,
            cross_align: align,
        ),
        [row],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    #[wasm_test]
    fn the_time_is_drawn_as_written_in_deck_sans_at_the_bells_size() {
        let Node::Row(_, children) = bell_and_time(None, "6:30 am", 24.0, FontWeight::BOLD, WHITE)
        else {
            panic!("BUG: the alarm row is a row");
        };
        let Some(Node::Paragraph { base_style, .. }) = children.last() else {
            panic!("BUG: the time follows the bell");
        };
        assert_eq!(
            (
                base_style.size,
                base_style.family,
                base_style.text_transform
            ),
            (24, FontFamily::DeckSans, TextTransform::None)
        );
    }

    #[wasm_test]
    fn a_cell_holds_its_row_against_the_edge_it_is_anchored_at() {
        let placed = |anchor| {
            let Node::Column(props, _) =
                alarm_cell(anchor, 240.0, 1_280.0, 25.0, Node::Spacer { flex: 1.0 })
            else {
                panic!("BUG: an alarm cell is a column");
            };
            (props.inset_left, props.width, props.cross_align)
        };
        assert_eq!(
            placed(AlarmAnchor::LeftX(900.0)),
            (900.0, 380.0, CrossAlign::Start),
            "the bell starts at the anchor and the row runs to the viewport's edge"
        );
        assert_eq!(
            placed(AlarmAnchor::RightX(300.0)),
            (0.0, 300.0, CrossAlign::End),
            "the time ends at the anchor"
        );
    }
}
