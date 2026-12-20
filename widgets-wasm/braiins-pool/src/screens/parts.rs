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

//! Bucket-free fragments shared by the screens' per-size layouts:
//!  - design tokens
//!  - the header-left run and hero stat pairs
//!  - cards and stat blocks
//!  - the workers-by-state panel and payout meter
//!  - the unbound bind-hint body
//!
//! Every fragment takes its geometry from parameters; which variant a
//! frame gets is the layouts' decision.

use core::num::NonZeroUsize;

use bmc_wasm_sdk::figure::{Affixed, Digits, Figure};
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::{Availability, Hashrate};
use bmc_wasm_sdk::typography::{LDQUO, NBSP, RDQUO};
use bmc_wasm_sdk::*;

use crate::model::{SizeBucket, WorkerCounts};
use crate::screens::icons;

// Shared design tokens, mapped 1:1 to the Figma "Braiins Pool" frames.
// Metrics used by a single component live beside that component.

pub mod color {
    use bmc_wasm_sdk::{
        BLACK, Color, GRAY_40, GRAY_60, GRAY_80, GRAY_90, GREEN_50, ORANGE_40, RED_50, TEAL_30,
        VIOLET_50, VIOLET_60, WHITE,
    };

    pub const BG: Color = Color::from_hex(0x09_09_09);
    pub const BMM101_BG: Color = BLACK;
    /// Cards float on the background at the design's 70 % opacity.
    pub const CARD_BG: Color = Color::from_rgba(0x16, 0x16, 0x16, 179);
    pub const CARD_BORDER: Color = GRAY_90;
    pub const TEXT: Color = WHITE;
    pub const TEXT_MUTED: Color = GRAY_40;
    /// A "nothing there" callout; Carbon g100 `$text-placeholder`.
    pub const TEXT_ABSENT: Color = GRAY_60;
    pub const HASHRATE: Color = VIOLET_60;
    /// Hero values run one violet step lighter than the chart line.
    pub const HASHRATE_VALUE: Color = VIOLET_50;
    pub const WORKERS: Color = TEAL_30;
    pub const GRID: Color = GRAY_80;
    pub const STATE_OK: Color = GREEN_50;
    pub const STATE_LOW: Color = ORANGE_40;
    pub const STATE_OFF: Color = RED_50;
    pub const ERROR: Color = RED_50;
    pub const METER_FILL: Color = GREEN_50;
    pub const METER_TRACK: Color = GRAY_90;
    pub const SKELETON: Color = bmc_wasm_sdk::skeleton::ELEMENT_ON_DARK;
    /// The compact hero's `·`; no palette token carries #525252.
    pub const SEPARATOR: Color = Color::from_hex(0x52_52_52);
}

pub mod font {
    pub const TITLE: u32 = 24;
    /// Labels, subs, and legend — the design sets them all at 24.
    pub const BODY: u32 = 24;
    pub const VALUE: u32 = 32;
    /// The Small overview's single centered value.
    pub const HERO: u32 = 64;
    /// Chart tick labels: smaller than body so they fit their gutters
    /// with a margin off the frame edge.
    pub const TICK: u32 = 20;

    /// BMM101's scale, matching the other widgets' BMM101 frames.
    pub mod bmm101 {
        pub const TITLE: u32 = 14;
        pub const BODY: u32 = 20;
        pub const SUB: u32 = 16;
        pub const TICK: u32 = 14;
    }
}

pub mod space {
    pub const PADDING: f32 = 16.0;
    pub const GAP: f32 = 8.0;
}

/// The header-left run's logo and text sizes.
#[derive(Clone, Copy, Debug)]
pub struct TitleSize {
    pub logo: f32,
    pub text: u32,
}

impl TitleSize {
    pub const DECK: Self = Self {
        logo: 24.0,
        text: font::TITLE,
    };
    pub const BMM101: Self = Self {
        logo: 16.0,
        text: font::bmm101::TITLE,
    };
}

/// The header-left run: logo, widget title, and optionally the bound
/// account's name — all in the design's muted grey.
///
/// The account takes only the width the title leaves:
/// a long name ends in "…", inside its parentheses, and the title never wraps.
#[must_use]
pub fn header_left(account: Option<&str>, size: TitleSize) -> Node {
    let mut children = vec![
        inline_icon(&icons::LOGO, size.logo, Color::default()),
        text(
            "Braiins Pool",
            style!(size: size.text, weight: FontWeight::SEMIBOLD, color: color::TEXT_MUTED),
        ),
    ];
    if let Some(account) = account {
        let muted = || style!(size: size.text, color: color::TEXT_MUTED);
        children.push(row(
            props!(flex: 1.0, cross_align: CrossAlign::Center),
            [
                text("(", muted()),
                text(
                    account,
                    style!(size: size.text, color: color::TEXT_MUTED, text_overflow: TextOverflow::Ellipsis),
                ),
                text(")", muted()),
            ],
        ));
    }
    row(props!(gap: 8.0, cross_align: CrossAlign::Center), children)
}

/// BMM101's header box: Figma's line box for its title.
pub const BMM101_HEADER_H: f32 = 18.0;

/// BMM101's frame: the header, then `body` in what is left,
/// every gap the padding's width.
#[must_use]
pub fn bmm101_frame(account: Option<&str>, body: Node) -> Node {
    col(
        props!(padding: space::PADDING, gap: space::PADDING, background: color::BMM101_BG, flex: 1.0),
        [
            row(
                props!(height: BMM101_HEADER_H, cross_align: CrossAlign::Center),
                [header_left(account, TitleSize::BMM101)],
            ),
            body,
        ],
    )
}

// The typography voices. Every on-screen glyph goes through one of these
// (or a fragment built from them), each pinning `line_height: 1.0` so a
// text line is exactly its font size — the layouts' budgets count on it.

/// Muted body text: titles, labels, subs, units.
#[must_use]
pub fn label(content: &str, size: u32) -> Node {
    text(
        content,
        style!(size: size, color: color::TEXT_MUTED, line_height: 1.0),
    )
}

/// The explicit callout for a slot whose source answered empty — data
/// arrived and there is nothing there, as opposed to a loading skeleton.
/// The caller phrases it for its slot ("No payouts yet").
#[must_use]
pub fn absent(callout: &str, size: u32) -> Node {
    text(
        callout,
        style!(size: size, color: color::TEXT_ABSENT, line_height: 1.0),
    )
}

/// What a slot says for a source that failed. A slot under a title of its
/// own takes the bare word; an unlabelled one names what it stands for.
pub mod callout {
    pub const UNAVAILABLE: &str = "Unavailable";
    pub const HASHRATE: &str = "Hashrate unavailable";
    pub const HISTORY: &str = "History unavailable";
    pub const LAST_PAYOUT: &str = "Last payout unavailable";
    pub const WORKERS: &str = "Workers unavailable";
}

/// The placeholder for a slot whose source produced no value: `loading`
/// while an answer may still come, `unavailable` once one came back without
/// one. Both nodes are the caller's — a slot's shape is its own business.
#[must_use]
pub fn placeholder<T>(source: &Availability<T>, unavailable: Node, loading: Node) -> Node {
    if source.failed() {
        unavailable
    } else {
        loading
    }
}

/// [`placeholder`] for a slot with no written value,
/// whose source may have answered with one the language could not write.
#[must_use]
pub fn unwritten<T>(source: &Availability<T>, unavailable: Node, loading: Node) -> Node {
    if gave_up(source) {
        unavailable
    } else {
        loading
    }
}

/// Whether no value is coming: the source failed,
/// or answered with one the language could not write.
fn gave_up<T>(source: &Availability<T>) -> bool {
    source.failed() || source.as_option().is_some()
}

/// A value slot's content: the rendered value, or — when its source gave
/// none — the state that explains why. `Loading` may still become a value;
/// `Unavailable` will not.
#[derive(Clone, Copy, Debug)]
pub enum Slot<'a> {
    Value(Shown<'a>),
    Loading,
    Unavailable,
}

/// A rendered value as a slot shows it.
#[derive(Clone, Copy, Debug)]
pub enum Shown<'a> {
    /// Written by the device language, its unit styled apart.
    Figure(&'a Affixed),
    /// Drawn whole in the value's voice.
    Text(&'a str),
}

impl<'a> Slot<'a> {
    /// The slot for a `value` its caller rendered from `source`.
    #[must_use]
    pub fn new<T>(value: Option<Shown<'a>>, source: &Availability<T>) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None if gave_up(source) => Self::Unavailable,
            None => Self::Loading,
        }
    }
}

/// Significant digits the hashrate reads to, at the SI prefix it reads best in.
pub(super) const HASHRATE_DIGITS: NonZeroUsize =
    NonZeroUsize::new(4).expect("BUG: four is not zero");

/// The hashrate as the device language writes it, absent until the source answers.
#[must_use]
pub fn hashrate_figure(hashrate: &Availability<Hashrate>) -> Option<Affixed> {
    hashrate
        .as_option()
        .and_then(|hashrate| hashrate.figure_si(HASHRATE_DIGITS).format())
}

/// A count in full, grouped as the device language groups it: "2 395".
#[must_use]
pub fn count(count: usize) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count past 2^53 has no digit left to group"
    )]
    let count = count as f64;
    bare(count, 0)
}

/// `value` with no unit, its digits as the device language writes them: "2 495", "0,32".
#[must_use]
pub fn bare(value: f64, decimals: usize) -> String {
    Figure::number(value, Digits::Decimals(decimals))
        .format_text()
        .unwrap_or_else(|| callout::UNAVAILABLE.to_owned())
}

/// [`bare`] to `digits` significant digits: "390", "1,02".
#[must_use]
pub fn bare_significant(value: f64, digits: NonZeroUsize) -> String {
    Figure::number(value, Digits::Significant(digits))
        .format_text()
        .unwrap_or_else(|| callout::UNAVAILABLE.to_owned())
}

// Loading placeholders come from the SDK's Carbon skeleton builders; the
// widget only fixes the colour and the slots' text sizes.

/// A loading bar for a body-text slot, sized for `chars` glyphs.
#[must_use]
pub fn skeleton(chars: f32, size: u32) -> Node {
    skeleton::text(chars, size, color::SKELETON)
}

/// A loading bar for a value slot — Carbon's taller heading bar.
#[must_use]
pub fn skeleton_value(chars: f32, size: u32) -> Node {
    skeleton::heading(chars, size, color::SKELETON)
}

/// A loading block for a chart's plot area.
#[must_use]
pub fn skeleton_block(width: f32, height: f32) -> Node {
    skeleton::placeholder(width, height, color::SKELETON)
}

/// The payout meter's loading state: a track-thick bar in a row of the
/// same height [`meter_row`] gives the real meter, so the card's rhythm
/// holds in either state.
#[must_use]
pub fn skeleton_meter() -> Node {
    row(
        props!(height: METER_ROW_H, cross_align: CrossAlign::Center),
        [skeleton::fill(METER_TRACK_H, color::SKELETON)],
    )
}

/// A callout in a value line's own box: the text stays body-sized, the box
/// keeps the line's height, so a card whose neighbour did load holds its
/// title and footer on the row's shared baselines.
#[must_use]
pub fn absent_value(callout: &str, size: u32, body_size: u32) -> Node {
    #[expect(clippy::cast_precision_loss, reason = "a font size is exact in f32")]
    let height = size as f32;
    row(
        props!(height: height, cross_align: CrossAlign::Center),
        [absent(callout, body_size)],
    )
}

/// A body line's empty box: the footer of a slot with nothing to say and
/// nothing to wait for.
fn blank_line() -> Node {
    #[expect(clippy::cast_precision_loss, reason = "a font size is exact in f32")]
    let height = font::BODY as f32;
    row(props!(height: height), [])
}

/// A callout centered in a chart's plot area, in place of its loading block.
#[must_use]
pub fn absent_block(width: f32, height: f32, callout: &str, size: u32) -> Node {
    center(
        props!(width: width, height: height),
        [absent(callout, size)],
    )
}

/// The meter's slot when no payout is underway, spanning the title gap
/// too: the gap above the slot runs wider than the one below, so dead
/// center between the title and the footer — where the thin track reads
/// as floating — lies above the slot itself, out of a slot child's
/// reach. The caller drops its title gap in exchange.
#[must_use]
pub fn absent_meter(callout: &str, gaps: StatGaps) -> Node {
    let span = gaps.label_value + METER_ROW_H;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a small font size is exact in f32"
    )]
    let pad = (span + gaps.value_sub - font::BODY as f32) / 2.0;
    col(
        props!(height: span),
        [row(props!(height: pad), []), absent(callout, font::BODY)],
    )
}

/// A mixed-style body line as ONE paragraph node: cosmic lays every span
/// on a shared baseline, which separate text nodes cannot guarantee —
/// each face's glyph box centers in its own line box. Spans override
/// weight and colour; the family is line-wide (DeckSans, whose digits
/// carry the design's dotted zero).
#[must_use]
pub fn text_run(spans: Vec<Span>, size: u32) -> Node {
    paragraph(
        style!(size: size, color: color::TEXT_MUTED, family: FontFamily::DeckSans, line_height: 1.0),
        spans,
    )
}

/// A Bold value span in the series' colour — the hero-stat voice.
#[must_use]
pub fn value_span(value: &str, value_color: Color) -> Span {
    span(value, style!(weight: FontWeight::BOLD, color: value_color))
}

/// A value in the value voice, a figure's unit on the side its language puts it
/// — "500,0 PH/s". The unit takes the label's size and colour
/// but keeps the number's weight.
fn quantity_line(value: Shown<'_>, size: u32, label_size: u32, weight: FontWeight) -> Node {
    // One paragraph, so the unit sits on the number's own baseline.
    // Two nodes could not: `CrossAlign` offers no baseline option,
    // and `VerticalAlign::Baseline` is accepted but drawn as `Center`
    // (`bmc-render/src/gpu/renderer/text_draw.rs`).
    let spans = match value {
        Shown::Figure(written) => {
            written.spans((), style!(size: label_size, color: color::TEXT_MUTED))
        }
        Shown::Text(text) => vec![span(text, ())],
    };
    paragraph(
        style!(size: size, weight: weight, color: color::TEXT, family: FontFamily::DeckSans, line_height: 1.0),
        spans,
    )
}

/// A hero stat: grey label run into a Bold value in the series' colour.
/// The label carries its own trailing separator ("Active Workers: ").
#[must_use]
pub fn stat_pair(pair_label: &str, value: &str, value_color: Color, size: u32) -> Node {
    text_run(
        vec![span(pair_label, ()), value_span(value, value_color)],
        size,
    )
}

/// [`stat_pair`] for a figure, its number Bold in the series' colour
/// and its unit in the label's voice: "5m HR: 500,0 PH/s".
#[must_use]
pub fn stat_figure(pair_label: &str, written: &Affixed, value_color: Color, size: u32) -> Node {
    let mut spans = vec![span(pair_label, ())];
    spans.extend(figure_value_spans(written, value_color));
    text_run(spans, size)
}

/// A figure's spans in the hero-stat voice: a Bold number in `value_color`,
/// its unit in the run's own.
#[must_use]
pub fn figure_value_spans(written: &Affixed, value_color: Color) -> Vec<Span> {
    written.spans(style!(weight: FontWeight::BOLD, color: value_color), ())
}

/// A card's box behaviour: padding, whether content centers vertically,
/// and whether the card grows to fill its cell — one preset per design
/// frame that draws cards.
#[derive(Clone, Copy, Debug)]
pub struct CardSpec {
    pub pad_x: f32,
    pub pad_y: f32,
    pub centered: bool,
    pub fill: bool,
}

/// The Medium workers card sits at its natural size.
pub const CARD_M: CardSpec = CardSpec {
    pad_x: 16.0,
    pad_y: 16.0,
    centered: false,
    fill: false,
};
/// Large cards stretch to their row, content at the top.
pub const CARD_L: CardSpec = CardSpec {
    pad_x: 24.0,
    pad_y: 16.0,
    centered: false,
    fill: true,
};
/// Fullscreen tiles stretch, content at the top: with loading skeletons
/// standing in for absent lines, start-justified content never reflows.
pub const CARD_FULL_TILE: CardSpec = CardSpec {
    pad_x: 24.0,
    pad_y: 16.0,
    centered: false,
    fill: true,
};
/// The Fullscreen workers card fills its column top-down.
pub const CARD_FULL_WORKERS: CardSpec = CardSpec {
    pad_x: 16.0,
    pad_y: 16.0,
    centered: false,
    fill: true,
};

/// A bordered stat card. `PropsData` padding is uniform, so the design's
/// wider horizontal padding is emulated with fixed side insets.
#[must_use]
pub fn card(spec: CardSpec, child: Node) -> Node {
    let inset = spec.pad_x - spec.pad_y;
    let body = if inset > 0.0 {
        row(
            props!(),
            [
                col(props!(width: inset), []),
                // Grown rather than content-sized: a content-sized body sizes
                // the payout meter to its widest text line, not to the card.
                col(props!(flex: 1.0), [child]),
                col(props!(width: inset), []),
            ],
        )
    } else {
        child
    };
    let justify = if spec.centered {
        Justify::Center
    } else {
        Justify::Start
    };
    let flex = if spec.fill { 1.0 } else { 0.0 };
    col(
        props!(
            background: color::CARD_BG,
            border_radius: 8.0,
            border_width: 1.0,
            border_color: color::CARD_BORDER,
            padding: spec.pad_y,
            justify_content: justify,
            flex: flex,
        ),
        [body],
    )
}

/// Vertical rhythm of a [`stat_block`]: the design tightens the gaps as
/// the frames grow cards around the blocks.
#[derive(Clone, Copy, Debug)]
pub struct StatGaps {
    pub label_value: f32,
    pub value_sub: f32,
}

/// Borderless stat blocks on the Medium overview.
pub const STAT_OPEN: StatGaps = StatGaps {
    label_value: 16.0,
    value_sub: 8.0,
};
/// Carded blocks on the Large overview.
pub const STAT_TIGHT: StatGaps = StatGaps {
    label_value: 8.0,
    value_sub: 4.0,
};
/// Carded blocks on the Fullscreen overview.
pub const STAT_ROOMY: StatGaps = StatGaps {
    label_value: 16.0,
    value_sub: 4.0,
};

/// A label / value / sub stack, optionally led by a legend dot in the
/// colour of the chart line the value belongs to. A slot without a value
/// keeps its place — loading or unavailable, the stack holds still — and
/// `value_chars` sizes the loading bar to the string it stands in for.
#[must_use]
pub fn stat_block(
    dot: Option<Color>,
    block_label: &str,
    value: Slot<'_>,
    sub: Option<&str>,
    gaps: StatGaps,
    value_chars: f32,
) -> Node {
    let title = match dot {
        Some(dot_color) => row(
            props!(gap: 8.0, cross_align: CrossAlign::Center),
            [
                canvas(
                    props!(width: 8.0, height: 8.0),
                    [Draw::circle(4.0, 4.0, 4.0, dot_color)],
                ),
                label(block_label, font::BODY),
            ],
        ),
        None => label(block_label, font::BODY),
    };
    let value_line: Node = match value {
        Slot::Value(value) => quantity_line(value, font::VALUE, font::BODY, FontWeight::SEMIBOLD),
        Slot::Loading => skeleton_value(value_chars, font::VALUE),
        Slot::Unavailable => absent_value(callout::UNAVAILABLE, font::VALUE, font::BODY),
    };
    // A sub qualifies a value ("5m Average", "≈ USD 10.04"), so it goes with
    // one: the slot keeps its height, with nothing left to say or wait for.
    let sub_line = match sub {
        _ if matches!(value, Slot::Unavailable) => blank_line(),
        Some(sub) => label(sub, font::BODY),
        // Subs run "5m Average" to "≈ USD 10.04".
        None => skeleton(10.0, font::BODY),
    };
    stat_stack(title, value_line, sub_line, gaps)
}

/// The three-slot rhythm every card in a row shares: a title line,
/// a middle slot of the value line's height, and a footer line.
/// One shared stack is what keeps the titles and footers on common
/// baselines, whatever each middle holds — a value, a meter, or a bar.
#[must_use]
pub fn stat_stack(title: Node, middle: Node, footer: Node, gaps: StatGaps) -> Node {
    col(
        props!(gap: gaps.label_value),
        [title, col(props!(gap: gaps.value_sub), [middle, footer])],
    )
}

/// The Small overview's single centered hashrate value.
#[must_use]
pub fn hero_value(value: Shown<'_>, label_size: u32) -> Node {
    quantity_line(value, font::HERO, label_size, FontWeight::BOLD)
}

/// The payout meter's track thickness — heavier than the design's 8 px,
/// which reads as a hairline against the 24 px lines around it.
pub const METER_TRACK_H: f32 = 12.0;

/// The meter's row: as tall as a card's value line, so a payout card keeps
/// the same three-slot rhythm as the stat cards beside it. The row also
/// pins the bar against its node's built-in flex growth.
#[expect(
    clippy::cast_precision_loss,
    reason = "a small font size is exact in f32"
)]
pub const METER_ROW_H: f32 = font::VALUE as f32;

#[must_use]
pub fn meter_row(fraction: f32) -> Node {
    row(
        props!(height: METER_ROW_H, cross_align: CrossAlign::Center),
        [progress_bar(
            Some("next-payout"),
            METER_TRACK_H,
            ProgressMode::Meter(fraction),
            false,
            color::METER_FILL,
            color::METER_TRACK,
            color::CARD_BG,
            None,
        )],
    )
}

/// Icon and colour for a worker state.
#[must_use]
pub fn worker_state_glyph(state: WorkerState) -> (&'static Svg, Color) {
    match state {
        WorkerState::All => (&icons::WORKERS_ALL, color::WORKERS),
        WorkerState::Active => (&icons::WORKERS_OK, color::STATE_OK),
        WorkerState::Low => (&icons::WORKERS_LOW, color::STATE_LOW),
        WorkerState::Offline => (&icons::WORKERS_OFF, color::STATE_OFF),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    All,
    Active,
    Low,
    Offline,
}

/// A fixed-size inline icon: a canvas of exactly the icon's box.
fn inline_icon(svg: &Svg, size: f32, color: Color) -> Node {
    canvas(
        props!(width: size, height: size),
        [Draw::svg_contain(svg, size, color).with_anti_alias()],
    )
}

/// Row rhythm of the workers panel; the Fullscreen frame spreads the
/// rows out and leads with the all-workers total.
#[derive(Clone, Copy, Debug)]
pub struct WorkersSpec {
    pub include_all: bool,
    pub icon: f32,
    pub count_line_height: f32,
    pub rows_gap: f32,
}

pub const WORKERS_COMPACT: WorkersSpec = WorkersSpec {
    include_all: false,
    icon: 24.0,
    count_line_height: 1.0,
    rows_gap: 8.0,
};
/// The design spaces Fullscreen rows by 12 px pads around 48 px lines;
/// the pads fold into the gap, the line height carries the rest.
pub const WORKERS_ROOMY: WorkersSpec = WorkersSpec {
    include_all: true,
    icon: 32.0,
    count_line_height: 1.5,
    rows_gap: 32.0,
};

/// A count in `k` form from `plain_below` up — "2 495", then "10,3k" —
/// the one form the design's chart ticks and the workers panel share;
/// they differ only in where they switch.
#[must_use]
pub fn condensed_count(value: f64, plain_below: f64) -> String {
    if value >= plain_below {
        fmt!("{}k", bare(value / 1_000.0, 1).as_str())
    } else {
        bare(value, 0)
    }
}

/// The panel keeps every digit up to here: "9 999" is the widest run
/// its Medium column seats, and `k` form holds that width to 99 949.
const COUNT_PLAIN_BELOW: f64 = 10_000.0;

/// A worker count for the panel's column.
#[must_use]
pub fn worker_count(count: usize) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count past 2^53 has no digit left that condensing would keep"
    )]
    let value = count as f64;
    condensed_count(value, COUNT_PLAIN_BELOW)
}

/// Workers-by-state panel: a "Workers" title over one icon + count line
/// per state.
#[must_use]
pub fn workers_panel(workers: &Availability<WorkerCounts>, spec: &WorkersSpec) -> Node {
    let line = |state: WorkerState, count: Option<usize>| {
        let count_line = match count {
            Some(count) => text(
                worker_count(count),
                style!(size: font::VALUE, weight: FontWeight::SEMIBOLD, color: color::TEXT, family: FontFamily::DeckSans, line_height: spec.count_line_height),
            ),
            // The bar squares off against the icon beside it,
            // which the frames size differently.
            None => skeleton::placeholder(spec.icon * 2.5, spec.icon, color::SKELETON),
        };
        let (svg, glyph_color) = worker_state_glyph(state);
        row(
            props!(gap: 12.0, cross_align: CrossAlign::Center),
            [inline_icon(svg, spec.icon, glyph_color), count_line],
        )
    };
    let rows = |counts: Option<&WorkerCounts>| {
        let mut lines = vec![];
        if spec.include_all {
            // Saturating: `usize` is 32-bit on wasm32, and the parse admits any
            // count up to `u32::MAX`, so four of them need not sum inside one.
            let total = counts.map(|c| {
                c.active
                    .saturating_add(c.low)
                    .saturating_add(c.offline)
                    .saturating_add(c.disabled)
            });
            lines.push(line(WorkerState::All, total));
        }
        lines.push(line(WorkerState::Active, counts.map(|c| c.active)));
        lines.push(line(WorkerState::Low, counts.map(|c| c.low)));
        lines.push(line(WorkerState::Offline, counts.map(|c| c.offline)));
        col(props!(gap: spec.rows_gap), lines)
    };
    // One callout for the panel, not the same word down every state's row.
    let body = placeholder(
        workers,
        absent(callout::UNAVAILABLE, font::BODY),
        rows(workers.as_option()),
    );

    col(props!(gap: 10.0), vec![label("Workers", font::BODY), body])
}

/// Where the unbound state points the operator: the Deck web app
/// on the current network. Empty strings drop their line, down
/// to the bare instruction when the network is unknown.
#[derive(Clone, Debug, Default)]
pub struct BindHint {
    pub ssid: String,
    pub url: String,
}

const BIND_LINE_GAP: f32 = 12.0;

/// Leading inside the hint's wrapped prose — the widget's only wrapping copy,
/// so unlike the single-line voices it needs real leading.
///
/// Declared rather than left to the default
/// so the QR can match the block's height.
const BIND_LINE_HEIGHT: f32 = 1.3;

/// The instruction's wrapped line count at each band's design cap.
const BIND_INSTRUCTION_LINES: f32 = 2.0;

/// The smallest QR the widget draws: a bind URL is 29 modules across
/// at the default quiet zone, so this holds four pixels each
/// — what a camera needs.
const QR_MIN_SIZE: f32 = 116.0;

const BIND_ROW_GAP: f32 = 32.0;

/// The column a frame narrower than its band wraps its prose in. The frame's
/// own width fits, but splits the sentence and the network line as a full
/// line over a stub; this breaks each near its middle instead.
const BIND_NARROW_TEXT_W: f32 = 215.0;
/// BMM101's, for its smaller prose: wide enough to seat the widest bind URL,
/// `http://` and a full dotted quad, which cannot wrap.
const BMM101_BIND_NARROW_TEXT_W: f32 = 220.0;

/// The network line's rendered height, in lines.
/// It is the one run whose length is the operator's: a name long enough
/// to wrap only shifts where the QR squares off, never whether the prose fits.
const BIND_NETWORK_LINES: f32 = 2.0;

/// The hint text block's height, so a QR beside it squares off against it:
/// its rendered `lines` at the hint's leading, with a gap between `blocks`.
#[expect(
    clippy::cast_precision_loss,
    reason = "a small font size and line count are exact in f32"
)]
fn bind_text_height(lines: f32, blocks: usize, size: u32) -> f32 {
    let line = size as f32 * BIND_LINE_HEIGHT;
    lines * line + BIND_LINE_GAP * blocks.saturating_sub(1) as f32
}

/// The size the state screens set their prose in.
fn body_size(bucket: SizeBucket) -> u32 {
    match bucket {
        SizeBucket::Bmm101 => font::bmm101::BODY,
        SizeBucket::Small | SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full => font::BODY,
    }
}

/// Unbound-state body: centered bind instructions, led
/// by a QR code to the Deck web app where the frame fits one.
#[must_use]
pub fn unbound_body(bucket: SizeBucket, frame_width: f32, hint: &BindHint) -> Node {
    let body = body_size(bucket);
    // The wide frames run the QR beside the text; the narrow ones stack it.
    let beside = matches!(
        bucket,
        SizeBucket::Medium | SizeBucket::Full | SizeBucket::Bmm101
    );
    let text_align = if beside {
        TextAlign::Left
    } else {
        TextAlign::Center
    };
    // Cap the run so long instruction lines wrap instead of overflowing
    // the centered box, and so the wrap lands on balanced lines rather
    // than a full line over a stub: the stacked frames cap near half
    // the sentence's width, Medium near the width left beside its QR.
    // BMM101 has none, so it always takes the narrow column.
    let design_cap = match bucket {
        SizeBucket::Small => Some(274.0),
        SizeBucket::Medium => Some(572.0),
        SizeBucket::Large => Some(440.0),
        SizeBucket::Full => Some(700.0),
        SizeBucket::Bmm101 => None,
    };
    let content_w = frame_width - 2.0 * space::PADDING;
    // A cap is drawn for its band's design frame, which can outrun a viewport
    // that snapped to that band; without one that fits, the frame is narrow.
    let cap = design_cap.filter(|cap| *cap <= content_w);
    let narrow = cap.is_none();
    // The smallest frame fits the instruction and the address only;
    // the wrapped full sentence plus a network line runs past its 220px.
    // A narrow frame keeps the network line but takes the short sentence.
    let compact = bucket == SizeBucket::Small;
    let instruction = if bucket == SizeBucket::Bmm101 {
        // A column that seats the widest URL takes "the" onto the first line;
        // the glue keeps it with "Deck" instead.
        fmt!("Bind an account in the{NBSP}Deck web app")
    } else if compact || narrow {
        "Bind an account in the Deck web app".to_owned()
    } else {
        "Bind a Braiins Pool account in the Deck web app to see your stats.".to_owned()
    };
    // Rendered lines, not paragraphs: the QR squares off against what
    // the prose actually occupies, and a narrow column wraps the network line.
    let mut rendered = BIND_INSTRUCTION_LINES;
    let mut lines = vec![text(
        instruction,
        style!(size: body, color: color::TEXT, align: text_align, line_height: BIND_LINE_HEIGHT),
    )];
    if !compact && !hint.ssid.is_empty() {
        rendered += if narrow { BIND_NETWORK_LINES } else { 1.0 };
        lines.push(text(
            fmt!("On the network {LDQUO}{}{RDQUO}", hint.ssid),
            style!(size: body, color: color::TEXT_MUTED, align: text_align, line_height: BIND_LINE_HEIGHT),
        ));
    }
    if !hint.url.is_empty() {
        rendered += 1.0;
        lines.push(text(
            hint.url.as_str(),
            style!(size: body, color: color::WORKERS, align: text_align, line_height: BIND_LINE_HEIGHT),
        ));
    }
    // Beside the text the QR takes the block's height, so the two square off.
    let qr_size = if beside {
        Some(bind_text_height(rendered, lines.len(), body).max(QR_MIN_SIZE))
    } else {
        match bucket {
            SizeBucket::Large => Some(170.0),
            SizeBucket::Small | SizeBucket::Medium | SizeBucket::Full | SizeBucket::Bmm101 => None,
        }
    };
    let narrow_text_w = if bucket == SizeBucket::Bmm101 {
        BMM101_BIND_NARROW_TEXT_W
    } else {
        BIND_NARROW_TEXT_W
    };
    // Beside the prose a narrow frame sizes the row from its parts: capping
    // the row itself would take back from the column whatever the QR grew by.
    // Stacked, there is no row to sum, so the frame's own width is the cap.
    let max_w = match qr_size.filter(|_| narrow && beside) {
        Some(qr) => qr + BIND_ROW_GAP + narrow_text_w,
        None => cap.unwrap_or(content_w),
    };
    let qr_code = qr_size.filter(|_| !hint.url.is_empty()).map(|size| {
        canvas(
            props!(width: size, height: size),
            [Draw::qr(0.0, 0.0, size, &hint.url, QrStyle::default())],
        )
    });
    let mut cells: Vec<Node> = qr_code.into_iter().collect();
    let content = if beside {
        cells.push(col(props!(gap: 12.0), lines));
        row(
            props!(gap: BIND_ROW_GAP, cross_align: CrossAlign::Start, max_width: max_w),
            cells,
        )
    } else {
        cells.append(&mut lines);
        col(
            props!(gap: 16.0, cross_align: CrossAlign::Center, max_width: max_w),
            cells,
        )
    };
    if narrow {
        // The tuned cap leaves real slack on a narrow frame; centring would
        // strand it on both sides, so the block starts at the padding.
        col(
            props!(flex: 1.0, justify_content: Justify::Center, cross_align: CrossAlign::Start),
            [content],
        )
    } else {
        center(props!(flex: 1.0), [content])
    }
}

/// Denied-state body: the API recognizes the key but refuses its reads
/// (HTTP 401/403), so waiting will not help — the key must be reissued
/// with monitoring access.
#[must_use]
pub fn denied_body(bucket: SizeBucket) -> Node {
    // One text node per line: free wrapping breaks wherever
    // the width runs out; these breaks keep the lines balanced.
    //
    // The short frames fit a nudge toward the key's settings
    // and nothing more — 140 px of body against 190 for the full stack
    // — and Medium runs that nudge on one line, being the wide one of the two.
    let detail: &[&str] = match bucket {
        SizeBucket::Small => &["Check the API key's", "permissions"],
        SizeBucket::Medium | SizeBucket::Bmm101 => &["Check the API key's permissions"],
        SizeBucket::Large => &[
            "The account's API key cannot read pool stats.",
            "Reissue it in the pool's settings",
            "with monitoring access.",
        ],
        SizeBucket::Full => &[
            "The account's API key cannot read pool stats.",
            "Reissue it in the pool's settings with monitoring access.",
        ],
    };
    let (icon, gap) = if bucket == SizeBucket::Small {
        (32.0, space::GAP)
    } else {
        (48.0, 12.0)
    };
    let body = body_size(bucket);
    let lines: Vec<Node> = detail
        .iter()
        .map(|line| {
            text(
                *line,
                style!(size: body, color: color::TEXT_MUTED, line_height: BIND_LINE_HEIGHT),
            )
        })
        .collect();
    center(
        props!(flex: 1.0),
        [col(
            props!(gap: gap, cross_align: CrossAlign::Center),
            [
                canvas(
                    props!(width: icon, height: icon),
                    [Draw::svg_builtin(
                        0.0,
                        0.0,
                        icon,
                        icon,
                        ICON_ERROR,
                        color::ERROR,
                    )],
                ),
                // The heading keeps to body size, on every frame.
                text(
                    "Access denied",
                    style!(size: body, weight: FontWeight::SEMIBOLD, color: color::TEXT, line_height: 1.0),
                ),
                col(props!(cross_align: CrossAlign::Center), lines),
            ],
        )],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::typography::NBSP;
    use bmc_wasm_sdk::wasm_test;

    use super::*;

    #[wasm_test]
    fn a_number_the_language_cannot_write_is_unavailable() {
        let three = NonZeroUsize::new(3).expect("BUG: three is not zero");
        assert_eq!(bare(f64::NAN, 0), callout::UNAVAILABLE);
        assert_eq!(bare_significant(f64::NAN, three), callout::UNAVAILABLE);
    }

    #[wasm_test]
    fn a_count_the_column_seats_keeps_every_digit() {
        assert_eq!(worker_count(0), "0");
        assert_eq!(worker_count(1_628), format!("1{NBSP}628"));
        assert_eq!(worker_count(9_999), format!("9{NBSP}999"));
    }

    /// Past the column's widest whole number the count takes `k` form,
    /// which holds the same five glyphs through the highest count
    /// the design's Medium column is sized for.
    #[wasm_test]
    fn a_count_past_the_column_condenses() {
        assert_eq!(worker_count(10_000), "10,0k");
        assert_eq!(worker_count(10_345), "10,3k");
        assert_eq!(worker_count(99_949), "99,9k");
    }

    #[wasm_test]
    fn a_bound_account_gives_way_inside_its_parentheses() {
        const ACCOUNT: &str = "an-account-name-no-header-seats-whole";

        let Node::Row(_, children) = header_left(Some(ACCOUNT), TitleSize::DECK) else {
            panic!("BUG: the header-left run is a row");
        };
        let Some(Node::Row(props, run)) = children.get(2) else {
            panic!("BUG: the account run follows the title");
        };
        assert!(
            props.flex > 0.0,
            "only a growing run takes just the width the title leaves"
        );
        let texts: Vec<_> = run
            .iter()
            .map(|node| {
                let Node::Paragraph {
                    base_style, spans, ..
                } = node
                else {
                    panic!("BUG: the account run holds text only, got {node:?}");
                };
                (spans[0].text.as_str(), base_style.text_overflow)
            })
            .collect();
        assert_eq!(
            texts,
            [
                ("(", TextOverflow::Wrap),
                (ACCOUNT, TextOverflow::Ellipsis),
                (")", TextOverflow::Wrap),
            ]
        );
        assert!(
            matches!(header_left(None, TitleSize::DECK), Node::Row(_, children) if children.len() == 2),
            "an unbound header carries no account run"
        );
    }

    #[wasm_test]
    fn workers_panel_assembles_in_both_rhythms() {
        let counts = Availability::Available(WorkerCounts {
            active: 1_628,
            low: 758,
            offline: 102,
            disabled: 7,
        });
        let _ = workers_panel(&counts, &WORKERS_COMPACT);
        let _ = workers_panel(&counts, &WORKERS_ROOMY);
        let _ = workers_panel(&Availability::default(), &WORKERS_ROOMY);
    }
}
