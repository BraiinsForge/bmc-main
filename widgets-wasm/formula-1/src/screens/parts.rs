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

//! Fragments every screen shares, and the design tokens behind them.
//! Each takes its geometry from parameters; the screen decides which.

use bmc_wasm_sdk::*;

use bmc_wasm_sdk::figure::{Digits, Figure};
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::typography::unbroken;

use crate::images::{self, ImageKind};
use crate::model::{ImageUrl, SizeBucket};
use crate::screens::icons;

// The Figma variables these screens draw from:
// white text, Gray/40 muted, Gray/90 rules.
pub mod color {
    use bmc_wasm_sdk::{Color, GRAY_40, GRAY_90, WHITE};

    pub const BG: Color = Color::from_hex(0x00_00_00);
    pub const TEXT: Color = WHITE;
    pub const TEXT_MUTED: Color = GRAY_40;
    pub const DIVIDER: Color = GRAY_90;
    pub const BRAND: Color = Color::from_hex(0xE1_06_00);
    pub const PLACEHOLDER: Color = GRAY_90;
}

/// What a labelled row reads as where the payload named no value.
///
/// Never written at a call site: absence travels as `None`,
/// and [`stat_value`] alone draws this — so a blank cannot be
/// painted as though it held something.
const UNKNOWN: &str = "N/A";

/// What a table cell reads as where the payload left its number out.
/// The position column is sized for the two digits a place takes,
/// and `N/A` overruns it at the widest frame's row font.
pub const NO_TABLE_VALUE: &str = "—";

pub mod font {
    use crate::model::SizeBucket;

    pub const TITLE: u32 = 24;
    /// Every table row, at every BMC100 frame.
    pub const ROW: u32 = 20;
    /// The subtitle, which the narrow frames set smaller.
    pub const SUBTITLE_MEDIUM: u32 = 20;
    pub const SUBTITLE_SMALL: u32 = 18;
    /// BMM101's header line, as its sibling widgets set theirs.
    pub const HEADER_BMM101: u32 = 14;
    /// BMM101's rows and stats, which seat ten to the frame.
    pub const ROW_BMM101: u32 = 16;

    /// The header's `F1` mark and the screen's title.
    #[must_use]
    pub fn header(bucket: SizeBucket) -> u32 {
        match bucket {
            SizeBucket::Bmm101 => HEADER_BMM101,
            SizeBucket::Small | SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full => TITLE,
        }
    }

    /// The message a board shows in place of data it does not have.
    #[must_use]
    pub fn notice(bucket: SizeBucket) -> u32 {
        match bucket {
            SizeBucket::Bmm101 => ROW_BMM101,
            SizeBucket::Small | SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full => ROW,
        }
    }
}

/// How far below its own box's middle a glyph renders, as a share of the font's size,
/// so artwork set beside text drops by this much to meet the letters.
///
/// Measured by eye against the testbed rather than derived:
/// the renderer's line box is not symmetric about the letters, and nothing in the tree
/// reports where a baseline landed. Text drawn onto a canvas needs none of this
/// — `Draw::text` takes a `valign` the renderer resolves to the font's own baseline.
pub const GLYPH_DROP: f32 = 0.04;

pub mod space {
    use crate::model::SizeBucket;

    pub const GAP: f32 = 8.0;

    /// The frame's padding, which the half-height frames tighten.
    #[must_use]
    pub fn padding(bucket: SizeBucket) -> f32 {
        match bucket {
            SizeBucket::Small | SizeBucket::Medium | SizeBucket::Bmm101 => 16.0,
            SizeBucket::Large | SizeBucket::Full => 24.0,
        }
    }

    /// What the header holds off the content under it,
    /// beyond the frame's gap.
    #[must_use]
    pub fn below_header(bucket: SizeBucket) -> f32 {
        match bucket {
            SizeBucket::Bmm101 => 10.0 - GAP,
            SizeBucket::Medium => 16.0 - GAP,
            SizeBucket::Small => 24.0 - GAP,
            SizeBucket::Large | SizeBucket::Full => 28.0 - GAP,
        }
    }

    /// What separates the header's pieces.
    #[must_use]
    pub fn header_gap(bucket: SizeBucket) -> f32 {
        match bucket {
            SizeBucket::Bmm101 => GAP,
            SizeBucket::Small | SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full => {
                GAP * 2.0
            }
        }
    }
}

/// The swept bars' height; their width keeps the artwork's own 10:1 aspect,
/// since fitting them to a square collapses them to a dash.
fn stripe_height(bucket: SizeBucket) -> f32 {
    match bucket {
        SizeBucket::Bmm101 => 16.0,
        SizeBucket::Small | SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full => 24.0,
    }
}

/// The frame every screen sits in: the design's black field, padded.
#[must_use]
pub fn frame(children: Vec<Node>, bucket: SizeBucket) -> Node {
    col(
        props!(
            background: color::BG,
            padding: space::padding(bucket),
            gap: space::GAP,
            flex: 1.0
        ),
        children,
    )
}

/// The `F1` mark, whatever the screen names itself, and optionally the
/// swept bars. Which frames carry the bars is the screen's call.
#[must_use]
pub fn header(content: Vec<Node>, stripe: bool, bucket: SizeBucket) -> Node {
    let mut children = vec![text(
        "F1",
        style!(size: font::header(bucket), weight: FontWeight::BOLD, color: color::TEXT),
    )];
    children.extend(content);
    if stripe {
        let height = stripe_height(bucket);
        let width = height * 10.0;
        // Absolutely positioned, as the design bleeds the bars through
        // the frame's padding to the widget's right edge.
        children.push(canvas(
            props!(
                width: width,
                height: height,
                inset_top: 0.0,
                inset_right: -space::padding(bucket)
            ),
            [
                Draw::svg(0.0, 0.0, width, height, &icons::BRAND_STRIPE, color::BRAND)
                    .with_anti_alias(),
            ],
        ));
    }
    col(
        props!(),
        [
            row(
                props!(gap: space::header_gap(bucket), cross_align: CrossAlign::Center),
                children,
            ),
            col(props!(height: space::below_header(bucket)), []),
        ],
    )
}

/// What the screen is, in the design's quieter weight.
#[must_use]
pub fn title(label: &str, bucket: SizeBucket) -> Node {
    text(
        unbroken(label),
        style!(size: font::header(bucket), color: color::TEXT_MUTED),
    )
}

/// What the screen is showing — a date range, a Grand Prix, a country.
///
/// Every caller names something the server chose,
/// so it ends in "…" where the header runs out of room for it.
#[must_use]
pub fn subtitle(label: &str, bucket: SizeBucket) -> Node {
    let size = match bucket {
        SizeBucket::Full | SizeBucket::Large => font::TITLE,
        SizeBucket::Medium => font::SUBTITLE_MEDIUM,
        SizeBucket::Small => font::SUBTITLE_SMALL,
        SizeBucket::Bmm101 => font::HEADER_BMM101,
    };
    text(
        label,
        style!(size: size, weight: FontWeight::SEMIBOLD, color: color::TEXT, line_height: 1.0, text_overflow: TextOverflow::Ellipsis),
    )
}

/// A run that takes only the width its row has left and is cut inside it,
/// so nothing else in the row gives way — an empty artwork box included.
#[must_use]
pub fn yielding(children: Vec<Node>) -> Node {
    row(
        props!(flex: 1.0, gap: space::GAP * 2.0, cross_align: CrossAlign::Center),
        children,
    )
}

#[must_use]
pub fn divider() -> Node {
    col(props!(height: 1.0, background: color::DIVIDER), [])
}

/// How a stat's label is set against its value.
#[derive(Clone, Copy, Debug)]
pub enum LabelWeight {
    /// The design's quieter label beside a bold value.
    Muted,
    /// The smallest frames set both alike, so the pair reads as one line.
    Strong,
}

/// Which half of a [`stat_row`] gives way when the row runs out:
/// the server's string, while the other half holds its whole width.
#[derive(Clone, Copy, Debug)]
pub enum Yields {
    Label,
    Value,
}

/// How one half of a [`stat_row`] meets the end of its room.
#[derive(Clone, Copy, Debug)]
enum Half {
    /// Cut with "…".
    Yields,
    /// One unbreakable line.
    Holds,
}

fn stat_half(content: &str, half: Half) -> (String, TextOverflow) {
    match half {
        Half::Yields => (content.to_owned(), TextOverflow::Ellipsis),
        Half::Holds => (unbroken(content), TextOverflow::Wrap),
    }
}

/// A stat's value, or [`UNKNOWN`] dimmed where the payload
/// named none or the language cannot write it.
/// The one place either is drawn, so absence always reads as absence.
fn stat_value(value: Option<&str>, size: u32, half: Half) -> Node {
    let (content, overflow, tone) = match value {
        Some(value) => {
            let (content, overflow) = stat_half(value, half);
            (content, overflow, color::TEXT)
        }
        None => (UNKNOWN.to_owned(), TextOverflow::Wrap, color::TEXT_MUTED),
    };
    text(
        content,
        style!(size: size, weight: FontWeight::SEMIBOLD, color: tone, align: TextAlign::Right, line_height: 1.0, text_overflow: overflow),
    )
}

/// A label and its value, pushed to opposite edges of one line.
#[must_use]
pub fn stat_row(
    label: &str,
    value: Option<&str>,
    size: u32,
    weight: LabelWeight,
    yields: Yields,
) -> Node {
    let (label_half, value_half) = match yields {
        Yields::Label => (Half::Yields, Half::Holds),
        Yields::Value => (Half::Holds, Half::Yields),
    };
    let (label, overflow) = stat_half(label, label_half);
    let label = match weight {
        LabelWeight::Strong => text(
            label,
            style!(size: size, weight: FontWeight::SEMIBOLD, color: color::TEXT, line_height: 1.0, text_overflow: overflow),
        ),
        LabelWeight::Muted => text(
            label,
            style!(size: size, color: color::TEXT_MUTED, line_height: 1.0, text_overflow: overflow),
        ),
    };
    row(
        props!(
            flex: 1.0,
            gap: space::GAP * 2.0,
            cross_align: CrossAlign::Center,
            justify_content: Justify::SpaceBetween
        ),
        [label, stat_value(value, size, value_half)],
    )
}

/// Rows sharing the column's height, ruled off from one another.
#[must_use]
pub fn stat_col(rows: Vec<Node>) -> Node {
    let mut children = Vec::new();
    for (index, stat) in rows.into_iter().enumerate() {
        if index > 0 {
            children.push(divider());
        }
        children.push(stat);
    }
    col(props!(flex: 1.0), children)
}

/// When a session starts, `Fri, 13:00`: its weekday and wall clock.
#[must_use]
pub fn session_when(at: LocalDateTime) -> Option<String> {
    at.format(
        DateShape::Weekday,
        NameWidth::Abbreviated,
        TimePrecision::Minute,
    )
}

/// `14 Jul`
fn day_and_month(at: CalendarDate) -> Option<String> {
    at.format(DateShape::DayMonth, NameWidth::Abbreviated)
}

/// A race weekend's span, which drops to one day when it is only one.
#[must_use]
pub fn date_range(start: CalendarDate, end: Option<CalendarDate>) -> Option<String> {
    end.filter(|end| *end != start)
        .and_then(|end| start.format_range(end, DateShape::DayMonth, NameWidth::Abbreviated))
        .or_else(|| day_and_month(start))
}

/// A championship total.
/// Nexus sends a decimal, but no points rule has awarded a fraction since 2022.
#[must_use]
pub fn points(total: f64) -> Option<String> {
    count(total)
}

/// A whole number with no unit, its digits
/// as the device writes them: `1,234`.
#[must_use]
pub fn count(value: impl Into<f64>) -> Option<String> {
    Figure::number(value.into(), Digits::Decimals(0)).format_text()
}

/// The largest box of `bitmap`'s own proportions that fits inside
/// `width`×`height`, and the offset that centres it there.
#[must_use]
pub fn contained(bitmap: (u32, u32), width: f32, height: f32) -> (f32, f32, f32, f32) {
    let (bitmap_width, bitmap_height) = bitmap;
    if bitmap_width == 0 || bitmap_height == 0 {
        return (0.0, 0.0, width, height);
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "bitmap dimensions are bounded by the kind's decode box, far inside f32"
    )]
    let (drawn_width, drawn_height) = (bitmap_width as f32, bitmap_height as f32);
    let scale = (width / drawn_width).min(height / drawn_height);
    let (fitted_width, fitted_height) = (drawn_width * scale, drawn_height * scale);
    (
        (width - fitted_width) / 2.0,
        (height - fitted_height) / 2.0,
        fitted_width,
        fitted_height,
    )
}

/// A cached remote image centred in a fixed box, as large as its own
/// proportions let it sit there, or `fallback` while nothing has arrived.
///
/// The box is what the layout reserves, so nothing the deployment sends
/// can move a row: a mark wider than it is tall pads above and below
/// rather than pushing its neighbours, and the placeholder holding the
/// space is the same size the image will occupy.
#[must_use]
pub fn remote_image(
    kind: ImageKind,
    url: &ImageUrl,
    width: f32,
    height: f32,
    fallback: Node,
) -> Node {
    let Some(resolved) = images::resolve(kind, url) else {
        return fallback;
    };
    let (x, y, drawn_width, drawn_height) =
        contained((resolved.width, resolved.height), width, height);
    canvas(
        props!(width: width, height: height),
        [Draw::bitmap_id(
            x,
            y,
            drawn_width,
            drawn_height,
            Some(resolved.bitmap),
        )],
    )
}

/// A team's mark: the server's logo once cached, the livery colour until
/// then. No constructor's artwork ships with the widget, so a mark whose
/// fetch has not answered is a coloured disc.
#[must_use]
pub fn team_mark(size: f32, url: &ImageUrl, livery: Color) -> Node {
    remote_image(
        ImageKind::TeamLogo,
        url,
        size,
        size,
        image_placeholder(size, Some(livery)),
    )
}

/// A flag's height beside text of `size`, a share of the type that keeps it inside the line.
#[must_use]
pub fn flag_height(size: u32) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "type is a few dozen points, exact in f32"
    )]
    let size = size as f32;
    size * 0.7
}

/// A country's flag, contain-drawn in the fixed box of [`flag_size`].
///
/// Flags once sized themselves on the trust that one provider's set is
/// internally consistent. The real set is not — national flags run from
/// square to 2:1 — so a column of them ragged, and dragged the trigram
/// beside each one along.
///
/// Two things put a flag level with that text. The text needs
/// `line_height: 1.0`, or its box stands a fifth taller than its
/// glyphs and the flag centres against the slack; and the flag drops
/// by [`GLYPH_DROP`] to meet letters that sit low in their own box.
#[must_use]
pub fn flag(height: f32, url: &ImageUrl) -> Node {
    let (width, height) = flag_size(height);
    let placeholder = col(
        props!(width: width, height: height, background: color::PLACEHOLDER),
        [],
    );
    col(
        props!(width: width),
        [
            // Twice the drop wanted: the box is centred as a whole, so
            // padding over the flag lowers it by half the padding.
            col(props!(height: height * GLYPH_DROP * 2.0), []),
            remote_image(ImageKind::Flag, url, width, height, placeholder),
        ],
    )
}

/// The box a flag is drawn in, as wide as its decode bound permits.
fn flag_size(height: f32) -> (f32, f32) {
    let (bound_width, bound_height) = ImageKind::Flag.decode_size();
    #[expect(
        clippy::cast_precision_loss,
        reason = "a decode bound is a small constant, far inside f32"
    )]
    let aspect = bound_width as f32 / bound_height as f32;
    (height * aspect, height)
}

/// Holds an image's box before it arrives, so the row does not reflow
/// when it lands. A livery fills a team's square; anything else is neutral.
#[must_use]
pub fn image_placeholder(size: f32, livery: Option<Color>) -> Node {
    // A livery stands in for a constructor's mark, and a saturated square
    // of it reads as something the screen meant to draw. Rounding says the
    // slot is waiting; the neutral fill is quiet enough to leave square.
    let radius = if livery.is_some() { size / 2.0 } else { 0.0 };
    col(
        props!(
            width: size,
            height: size,
            border_radius: radius,
            background: livery.unwrap_or(color::PLACEHOLDER)
        ),
        [],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::system::{self, DateFormat, NumberFormat};
    use bmc_wasm_sdk::typography::ENDASH;
    use bmc_wasm_sdk::wasm_test;
    use bmc_wasm_sdk::{Node, TextOverflow, TextTransform, cache, encode_image_meta};

    use super::{
        CalendarDate, LabelWeight, Yields, contained, count, date_range, flag, font, points,
        session_when, stat_row, unbroken,
    };
    use crate::images::{ImageKind, tag_for};
    use crate::model::ImageUrl;
    use crate::screens::fixtures::{weekend_day, weekend_time};

    /// Put a decoded flag of `width`×`height` behind `url`.
    fn seed_flag(url: &ImageUrl, width: u32, height: u32) {
        let meta = encode_image_meta(width, height, url.as_str().as_bytes());
        let rgba = vec![0_u8; 4 * width as usize * height as usize];
        cache::put(&tag_for(ImageKind::Flag, url), &meta, &rgba);
    }

    /// The width of the box the bitmap is actually drawn into, rather than
    /// of whatever wrapper holds it.
    fn drawn_box_width(node: &Node) -> f32 {
        match node {
            Node::Canvas { props, .. } => props.width,
            Node::Column(_, children) | Node::Row(_, children) => children
                .iter()
                .find_map(|child| match child {
                    Node::Canvas { props, .. } => Some(props.width),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("BUG: no canvas under the flag")),
            other => panic!("BUG: a flag is a box, not {other:?}"),
        }
    }

    #[wasm_test]
    fn a_flag_takes_one_width_whatever_shape_its_country_chose() {
        crate::images::invalidate_all();
        let wide = ImageUrl::from("https://flags.test/wide.png".to_owned());
        let square = ImageUrl::from("https://flags.test/square.png".to_owned());
        seed_flag(&wide, 40, 20);
        seed_flag(&square, 28, 28);

        let height = 22.4;
        let (expected, _) = super::flag_size(height);
        assert_eq!(drawn_box_width(&flag(height, &wide)), expected);
        assert_eq!(drawn_box_width(&flag(height, &square)), expected);
    }

    /// Every image but a flag draws through this, so a box that stretched
    /// its contents would distort the whole widget at once — which is how
    /// the flags, the marks and the headshots each went out squashed.
    #[wasm_test]
    fn a_box_pads_around_its_image_rather_than_stretching_it() {
        // Wider than its box: bars above and below, full width.
        assert_eq!(contained((100, 50), 40.0, 40.0), (0.0, 10.0, 40.0, 20.0));
        // Taller than its box: bars either side, full height.
        assert_eq!(contained((50, 100), 40.0, 40.0), (10.0, 0.0, 20.0, 40.0));
        // A square portrait in the frame that used to squash it.
        assert_eq!(
            contained((330, 330), 280.0, 300.0),
            (0.0, 10.0, 280.0, 280.0)
        );
        // Nothing decoded yet: the box stands rather than dividing by zero.
        assert_eq!(contained((0, 0), 40.0, 30.0), (0.0, 0.0, 40.0, 30.0));
    }

    /// Put the operator on `format`, since the snapshot is held per thread
    /// and `cargo test` hands one thread to several tests in turn.
    fn dates(format: DateFormat) {
        system::set_current(system::SnapshotBuilder::new().date_format(format).build());
    }

    /// A day in a month the weekend fixture does not run in.
    fn day_of(month: u8, day: u8) -> CalendarDate {
        CalendarDate {
            year: 2026,
            month,
            day,
            weekday: 0,
        }
    }

    #[wasm_test]
    fn a_total_reads_as_a_whole_number() {
        system::set_current(
            system::SnapshotBuilder::new()
                .number_format(NumberFormat::CommaGroupDotDecimal)
                .build(),
        );
        assert_eq!(
            points(325.0).as_deref(),
            Some("325"),
            "a whole total must not print its zero decimal"
        );
        assert_eq!(
            points(12.6).as_deref(),
            Some("13"),
            "a stray fraction rounds rather than truncates"
        );
    }

    #[wasm_test]
    fn a_count_the_language_cannot_write_is_none_for_the_row_to_draw() {
        assert_eq!(count(f64::NAN), None);
    }

    #[wasm_test]
    fn a_weekend_spanning_days_names_its_month_once() {
        dates(DateFormat::DdMmYyyyDot);
        let range = date_range(weekend_day(21), Some(weekend_day(23)));
        assert_eq!(range, Some(format!("21 {ENDASH} 23 Aug")));
    }

    #[wasm_test]
    fn a_weekend_of_one_day_reads_as_that_day() {
        dates(DateFormat::DdMmYyyyDot);
        assert_eq!(date_range(weekend_day(23), None).as_deref(), Some("23 Aug"));
        assert_eq!(
            date_range(weekend_day(23), Some(weekend_day(23))).as_deref(),
            Some("23 Aug")
        );
    }

    #[wasm_test]
    fn a_weekend_the_language_cannot_write_is_none_for_the_row_to_draw() {
        dates(DateFormat::DdMmYyyyDot);
        let unwritable = CalendarDate {
            year: 10_000,
            ..day_of(8, 23)
        };
        assert_eq!(date_range(unwritable, None), None);
    }

    #[wasm_test]
    fn a_weekend_crossing_a_month_names_both_of_them() {
        let across = (day_of(10, 30), Some(day_of(11, 1)));

        dates(DateFormat::DdMmYyyyDot);
        assert_eq!(
            date_range(across.0, across.1),
            Some(format!("30 Oct {ENDASH} 1 Nov")),
            "dropping the opening month reads as two days of November",
        );

        dates(DateFormat::MDYyyySlash);
        assert_eq!(
            date_range(across.0, across.1),
            Some(format!("Oct 30 {ENDASH} Nov 1"))
        );
        assert_eq!(
            date_range(weekend_day(21), Some(weekend_day(23))),
            Some(format!("Aug 21 {ENDASH} Aug 23")),
            "month-first names the month on both ends within one month too",
        );
    }

    /// American English writes the shared month once, first: `Aug 21 – 23`.
    #[wasm_test]
    fn following_the_language_the_language_writes_the_weekend() {
        system::set_current(
            system::SnapshotBuilder::new()
                .date_layout(system::DateLayout::FollowLanguage)
                .language("en-US")
                .build(),
        );
        let range = date_range(weekend_day(21), Some(weekend_day(23)))
            .expect("BUG: American English writes a weekend");

        assert!(
            range.starts_with("Aug 21") && range.ends_with("23"),
            "{range:?}"
        );
        assert_eq!(range.matches("Aug").count(), 1, "{range:?}");
    }

    #[wasm_test]
    fn a_session_starts_on_its_weekday_at_its_wall_clock() {
        dates(DateFormat::DdMmYyyyDot);
        assert_eq!(
            session_when(weekend_time(23, 13, 0)).as_deref(),
            Some("Sun, 13:00")
        );
        assert_eq!(
            session_when(weekend_time(21, 9, 5)).as_deref(),
            Some("Fri, 09:05")
        );
    }

    /// British English writes `pm`, and the session draws it so.
    #[wasm_test]
    fn a_session_draws_its_day_period_as_the_language_writes_it() {
        system::set_current(
            system::SnapshotBuilder::new()
                .time_format(system::TimeFormat::Hour12)
                .language("en-GB")
                .build(),
        );
        let session = stat_row(
            "Race",
            session_when(weekend_time(23, 13, 0)).as_deref(),
            font::ROW,
            LabelWeight::Muted,
            Yields::Label,
        );
        let Node::Row(_, halves) = session else {
            panic!("BUG: a stat row is a row");
        };
        let Some(Node::Paragraph {
            base_style, spans, ..
        }) = halves.last()
        else {
            panic!("BUG: a stat row's value is a paragraph");
        };
        let written: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert!(written.ends_with("pm"), "{written:?}");
        assert_eq!(
            (
                base_style.text_transform,
                spans
                    .iter()
                    .map(|span| span.text_transform)
                    .collect::<Vec<_>>()
            ),
            (TextTransform::None, vec![None]),
            "{written:?}"
        );
    }

    /// The half that holds can't wrap, so it keeps its whole width
    /// and the row takes its overrun out of the other half alone.
    #[wasm_test]
    fn a_stat_row_cuts_only_the_half_that_yields() {
        let halves = |node: Node| -> Vec<(String, TextOverflow)> {
            let Node::Row(_, children) = node else {
                panic!("BUG: a stat row is a row");
            };
            children
                .iter()
                .map(|child| {
                    let Node::Paragraph {
                        base_style, spans, ..
                    } = child
                    else {
                        panic!("BUG: a stat row holds text only, got {child:?}");
                    };
                    (spans[0].text.clone(), base_style.text_overflow)
                })
                .collect()
        };
        let row = |label, value, yields| {
            halves(stat_row(
                label,
                Some(value),
                font::ROW,
                LabelWeight::Muted,
                yields,
            ))
        };

        assert_eq!(
            row("Race Engineer", "Gianpiero Lambiase", Yields::Value),
            [
                (unbroken("Race Engineer"), TextOverflow::Wrap),
                ("Gianpiero Lambiase".to_owned(), TextOverflow::Ellipsis),
            ]
        );
        assert_eq!(
            row("Sprint Qualifying", "Fri 16:30", Yields::Label),
            [
                ("Sprint Qualifying".to_owned(), TextOverflow::Ellipsis),
                (unbroken("Fri 16:30"), TextOverflow::Wrap),
            ]
        );
    }
}
