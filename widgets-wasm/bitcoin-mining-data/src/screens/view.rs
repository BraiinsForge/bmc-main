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

use core::num::NonZeroUsize;

use bmc_wasm_sdk::figure::Affixed;
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::{Availability, Currency, CurrencyDisplay, Money};
use bmc_wasm_sdk::typography::unbroken;
use bmc_wasm_sdk::*;

use crate::model::{BitcoinData, DifficultyStats, Series, SizeBucket, Status, per_petahash};
use crate::screens::icons;
use crate::screens::parts::{self, color};

const FULL_COLUMN_WIDTH: f32 = 400.0;
const FULL_CHART_WIDTH: f32 = 368.0;
/// Inset from the cards' top and bottom edges, as the 26.02 screen padded its stats column.
const FULL_STATS_INSET: f32 = 16.0;
/// Significant digits the network hashrate reads to, at the prefix it reads best in.
const HASHRATE_DIGITS: NonZeroUsize = NonZeroUsize::new(4).expect("BUG: four is not zero");

#[derive(Clone, Debug)]
pub struct ViewData {
    pub bucket: SizeBucket,
    pub data: BitcoinData,
    pub status: Status,
}

#[derive(Debug, PartialEq, Eq)]
enum DisplayValue<V = String> {
    Value(V),
    Loading,
    Absent,
}

impl DisplayValue {
    fn into_text_and_color(self) -> (String, Color) {
        match self {
            Self::Value(value) => (value, color::VALUE),
            Self::Loading => (parts::LOADING.to_owned(), color::LABEL),
            Self::Absent => (parts::NOT_AVAILABLE.to_owned(), color::ABSENT),
        }
    }
}

fn availability_value<T, V>(
    source: &Availability<T>,
    render: impl FnOnce(&T) -> Option<V>,
) -> DisplayValue<V> {
    match source {
        Availability::Available(value) => {
            render(value).map_or(DisplayValue::Absent, DisplayValue::Value)
        }
        Availability::Unavailable => DisplayValue::Loading,
        Availability::Failed => DisplayValue::Absent,
    }
}

enum Quantity {
    /// Written by the language, its unit
    /// placed as the language places it.
    Figure(Affixed),
    /// The digits in a band of the widget's own,
    /// its suffix after them.
    Scaled { number: String, unit: &'static str },
}

fn primary_value<T>(
    source: &Availability<T>,
    render: impl FnOnce(&T) -> Option<Quantity>,
    sizes: parts::ValueSizes,
) -> Node {
    let content = match availability_value(source, render) {
        DisplayValue::Value(Quantity::Figure(written)) => {
            parts::figure_quantity(&written, sizes, color::VALUE)
        }
        DisplayValue::Value(Quantity::Scaled { number, unit }) => {
            parts::quantity(&number, unit, sizes, color::VALUE)
        }
        DisplayValue::Loading => {
            let (text, color) = DisplayValue::<String>::Loading.into_text_and_color();
            parts::primary(&text, sizes.number, color)
        }
        DisplayValue::Absent => parts::unavailable(sizes.number),
    };
    col(
        props!(height: parts::font_height(sizes.number), justify_content: Justify::Center),
        [content],
    )
}

fn stat_row<T>(
    label: &str,
    source: &Availability<T>,
    render: impl FnOnce(&T) -> Option<String>,
) -> Node {
    let (value, value_color) = availability_value(source, render).into_text_and_color();
    parts::stat_row(label, &value, value_color)
}

fn chart_or_status<'a, T>(
    source: &'a Availability<T>,
    select_series: impl FnOnce(&'a T) -> &'a Series,
    chart: parts::ChartBox,
    force_color: Option<Color>,
) -> Node {
    match source {
        Availability::Available(value) => {
            parts::sparkline(select_series(value), chart, force_color)
        }
        Availability::Unavailable => col(
            props!(width: chart.width, height: chart.height),
            [parts::muted("Loading history…", 16)],
        ),
        Availability::Failed => parts::unavailable_chart(chart.width, chart.height),
    }
}

const DECK_GRIDLINES: usize = 4;

const fn deck_chart(width: f32, height: f32) -> parts::ChartBox {
    parts::ChartBox {
        width,
        height,
        gridlines: DECK_GRIDLINES,
        corner_label: None,
    }
}

fn title_size(bucket: SizeBucket) -> parts::TitleSize {
    match bucket {
        SizeBucket::Bmm101 => parts::TitleSize {
            icon: 16.0,
            label: 14,
        },
        SizeBucket::Small | SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full => {
            parts::TitleSize {
                icon: 24.0,
                label: 24,
            }
        }
    }
}

/// Label, time and badge font sizes of an adjustment row.
type AdjustmentSizes = (u32, u32, u32);

fn adjustment_sizes(bucket: SizeBucket) -> AdjustmentSizes {
    match bucket {
        SizeBucket::Full => (24, 16, 24),
        SizeBucket::Large => (20, 16, 20),
        // The card is half Large's width, and Large's sizes overrun it.
        SizeBucket::Medium => (18, 14, 18),
        SizeBucket::Bmm101 => (20, 20, 20),
        SizeBucket::Small => (16, 12, 16),
    }
}

/// "5 days ago", as the language words it,
/// held on one line so a short row cuts its label instead.
const ADJUSTMENT_FORMAT: RelTimeFormat = RelTimeFormat {
    length: RelTimeLength::Long,
    segments: RelTimeSegments::Single,
    breaks: RelTimeBreaks::Never,
};

/// When an adjustment falls, the host wording it and keeping it current,
/// or what stands in while the stats load or after they fail.
fn adjustment_time(
    view: &ViewData,
    at: impl FnOnce(&DifficultyStats) -> Option<i64>,
    clamp: RelTimeClamp,
    lead: Option<&str>,
    size: u32,
) -> Node {
    let style = || style!(size: size, color: color::VALUE, line_height: 1.0);
    match availability_value(&view.data.difficulty_stats, at) {
        DisplayValue::Value(unix_secs) => {
            let live = relative_time_live(
                SystemTime { unix_secs },
                ADJUSTMENT_FORMAT,
                clamp,
                style().into(),
            );
            match lead {
                Some(lead) => row(
                    props!(cross_align: CrossAlign::Center),
                    [text(unbroken(lead), style()), live],
                ),
                None => live,
            }
        }
        DisplayValue::Loading => parts::muted(parts::LOADING, size),
        DisplayValue::Absent => parts::unavailable(size),
    }
}

fn previous_adjustment_row(view: &ViewData, sizes: AdjustmentSizes) -> Node {
    let (label_size, time_size, badge_size) = sizes;
    let stats = view.data.difficulty_stats.as_option().copied();
    let when = adjustment_time(
        view,
        |stats| stats.previous_adjustment_at,
        RelTimeClamp::ElapsedOnly,
        None,
        time_size,
    );
    parts::adjustment_row(
        "Prev Adjust",
        when,
        stats.and_then(|stats| stats.previous_adjustment_percent),
        label_size,
        badge_size,
    )
}

fn next_adjustment_row(view: &ViewData, sizes: AdjustmentSizes) -> Node {
    let (label_size, time_size, badge_size) = sizes;
    let stats = view.data.difficulty_stats.as_option().copied();
    let when = adjustment_time(
        view,
        |stats| stats.estimated_adjustment_at,
        RelTimeClamp::RemainingOnly,
        Some("~ "),
        time_size,
    );
    parts::adjustment_row(
        "Next Adjust",
        when,
        stats.and_then(|stats| stats.estimated_adjustment_percent),
        label_size,
        badge_size,
    )
}

/// A primary value's sizes: the unit takes the bucket's label size.
fn value_sizes(bucket: SizeBucket, number: u32) -> parts::ValueSizes {
    let (label_size, _, _) = adjustment_sizes(bucket);
    parts::ValueSizes {
        number,
        unit: label_size,
    }
}

fn deck_value_sizes(bucket: SizeBucket) -> parts::ValueSizes {
    let number = if bucket == SizeBucket::Large { 48 } else { 32 };
    value_sizes(bucket, number)
}

fn difficulty_value(view: &ViewData, sizes: parts::ValueSizes) -> Node {
    primary_value(
        &view.data.difficulty_stats,
        |stats| {
            stats.difficulty.map(|difficulty| {
                let (number, unit) = parts::difficulty_parts(difficulty);
                Quantity::Scaled { number, unit }
            })
        },
        sizes,
    )
}

fn hashprice_value(view: &ViewData, sizes: parts::ValueSizes) -> Node {
    primary_value(
        &view.data.hashrate_stats,
        |stats| {
            stats
                .hashprice_per_th_day
                .and_then(|value| parts::hashprice(per_petahash(value)))
                .map(Quantity::Figure)
        },
        sizes,
    )
}

fn difficulty_panel(view: &ViewData, chart: Option<parts::ChartBox>, show_previous: bool) -> Node {
    let sizes = adjustment_sizes(view.bucket);
    let mut upper = vec![
        parts::title(
            &icons::PICKAXE,
            WHITE,
            "Bitcoin Difficulty",
            None,
            title_size(view.bucket),
        ),
        row(
            props!(cross_align: CrossAlign::Center),
            [
                difficulty_value(view, deck_value_sizes(view.bucket)),
                spacer(1.0),
                parts::muted(if chart.is_some() { "1 year" } else { "" }, 24),
            ],
        ),
    ];
    if let Some(chart) = chart {
        upper.push(chart_or_status(
            &view.data.year_history,
            |series| series,
            chart,
            Some(color::DOWN),
        ));
    }
    let mut adjustments = Vec::new();
    if show_previous {
        adjustments.push(previous_adjustment_row(view, sizes));
        adjustments.push(parts::divider());
    }
    adjustments.push(next_adjustment_row(view, sizes));
    col(
        props!(
            background: TRANSPARENT,
            padding: 16.0,
            justify_content: Justify::SpaceBetween,
            flex: 1.0
        ),
        [
            col(props!(gap: parts::GAP), upper),
            col(props!(gap: parts::GAP), adjustments),
        ],
    )
}

fn hashprice_panel(view: &ViewData) -> Node {
    col(
        props!(
            background: TRANSPARENT,
            padding: 16.0,
            gap: if view.bucket == SizeBucket::Small { 6.0 } else { 24.0 },
            flex: 1.0
        ),
        [
            parts::title(
                &icons::CHART,
                WHITE,
                "Hash Price",
                None,
                title_size(view.bucket),
            ),
            hashprice_value(view, deck_value_sizes(view.bucket)),
        ],
    )
}

fn price_panel(view: &ViewData, chart: Option<parts::ChartBox>) -> Node {
    let stats = view.data.price_stats.as_option().copied();
    let change = stats
        .and_then(|stats| stats.change_24h_percent)
        .and_then(parts::percent_change);
    let summary = col(
        props!(gap: parts::GAP),
        [
            parts::title(
                &icons::BTC,
                TRANSPARENT,
                "BTC-USD",
                Some(parts::trend(
                    change.as_ref(),
                    true,
                    if view.bucket == SizeBucket::Full {
                        24
                    } else {
                        20
                    },
                )),
                title_size(view.bucket),
            ),
            primary_value(
                &view.data.price_stats,
                |stats| {
                    stats
                        .price
                        .and_then(|price| {
                            Money::new(price, Currency::UsDollar)
                                .figure(CurrencyDisplay::Code, 0)
                                .format()
                        })
                        .map(Quantity::Figure)
                },
                value_sizes(view.bucket, 32),
            ),
        ],
    );
    let mut children = vec![summary];
    if let Some(chart) = chart {
        children.push(chart_or_status(
            &view.data.day_history,
            |history| &history.price,
            chart,
            change.as_ref().map(parts::line_color),
        ));
    }
    col(
        props!(
            background: TRANSPARENT,
            padding: 16.0,
            justify_content: Justify::SpaceBetween,
            flex: 1.0
        ),
        children,
    )
}

fn hashrate_panel(view: &ViewData) -> Node {
    let change = view
        .data
        .day_history
        .as_option()
        .and_then(|history| parts::series_change_percent(&history.hashrate))
        .and_then(parts::percent_change);
    let chart = chart_or_status(
        &view.data.day_history,
        |history| &history.hashrate,
        deck_chart(FULL_CHART_WIDTH, 98.0),
        change.as_ref().map(parts::line_color),
    );
    let summary = col(
        props!(gap: parts::GAP),
        [
            parts::title(
                &icons::METER,
                WHITE,
                "Hashrate",
                Some(parts::trend(change.as_ref(), true, 24)),
                title_size(view.bucket),
            ),
            primary_value(
                &view.data.hashrate_stats,
                |stats| {
                    stats
                        .current
                        .and_then(|rate| rate.figure_si(HASHRATE_DIGITS).format())
                        .map(Quantity::Figure)
                },
                value_sizes(view.bucket, 32),
            ),
        ],
    );
    col(
        props!(
            background: TRANSPARENT,
            padding: 16.0,
            justify_content: Justify::SpaceBetween,
            flex: 1.0
        ),
        [summary, chart],
    )
}

/// One block every ten minutes, as the protocol targets.
const BLOCKS_PER_DAY: u64 = 144;
/// The blocks between two difficulty adjustments.
const BLOCKS_PER_EPOCH: u64 = 2_016;

fn network_stats(view: &ViewData) -> Node {
    col(
        props!(justify_content: Justify::SpaceBetween, flex: 1.0),
        [
            stat_row("Avg. Fees per Block", &view.data.hashrate_stats, |stats| {
                stats.avg_fees_btc.and_then(parts::bitcoin)
            }),
            stat_row("Fees % of Block Rew.", &view.data.hashrate_stats, |stats| {
                stats
                    .fees_percent
                    .and_then(|value| parts::percent(value, 2))
            }),
            stat_row("Total Mining Rev.", &view.data.hashrate_stats, |stats| {
                stats.revenue.and_then(parts::compact_revenue)
            }),
            stat_row(
                "Curr. Epoch Blk. Time",
                &view.data.difficulty_stats,
                |stats| stats.epoch_block_time_secs.map(parts::duration_minutes),
            ),
            stat_row("Block Height", &view.data.latest_block, |height| {
                Some(parts::count(*height))
            }),
            stat_row("Blocks in last 24h", &view.data.blocks_24h, |count| {
                Some(fmt!(
                    "{}/{}",
                    parts::count(*count),
                    parts::count(BLOCKS_PER_DAY)
                ))
            }),
            stat_row("Blocks this Epoch", &view.data.difficulty_stats, |stats| {
                stats
                    .epoch_block
                    .map(|block| fmt!("{}/{}", parts::count(block), parts::count(BLOCKS_PER_EPOCH)))
            }),
        ],
    )
}

fn small(view: &ViewData) -> Node {
    col(
        props!(background: color::BACKGROUND, flex: 1.0),
        [
            col(props!(height: 132.0), [difficulty_panel(view, None, false)]),
            parts::divider(),
            hashprice_panel(view),
        ],
    )
}

const BMM101_SPACING: f32 = 16.0;
const BMM101_VALUE_SIZE: u32 = 40;
/// Three gridlines, as the frame draws: a box this short would crowd the Deck's four.
/// The span label sits in the chart's corner: the value row that holds it on the Deck
/// is the row the chart itself occupies here.
const BMM101_CHART: parts::ChartBox = parts::ChartBox {
    width: 253.0,
    height: 78.0,
    gridlines: 3,
    corner_label: Some("1 year"),
};

/// The year chart runs beside the difficulty value here, not under it as on the Deck.
fn bmm101(view: &ViewData) -> Node {
    let title_size = title_size(view.bucket);
    let sizes = adjustment_sizes(view.bucket);
    let value_sizes = value_sizes(view.bucket, BMM101_VALUE_SIZE);
    let chart = chart_or_status(
        &view.data.year_history,
        |series| series,
        BMM101_CHART,
        Some(color::DOWN),
    );
    col(
        props!(
            background: color::BACKGROUND,
            padding: BMM101_SPACING,
            gap: BMM101_SPACING,
            flex: 1.0
        ),
        [
            row(
                props!(cross_align: CrossAlign::Start, gap: parts::GAP),
                [
                    col(
                        props!(gap: parts::GAP, flex: 1.0),
                        [
                            parts::title(
                                &icons::PICKAXE,
                                WHITE,
                                "Bitcoin Difficulty",
                                None,
                                title_size,
                            ),
                            difficulty_value(view, value_sizes),
                        ],
                    ),
                    chart,
                ],
            ),
            previous_adjustment_row(view, sizes),
            next_adjustment_row(view, sizes),
            parts::divider(),
            col(
                props!(gap: parts::GAP),
                [
                    parts::title(&icons::CHART, WHITE, "Hash Price", None, title_size),
                    hashprice_value(view, value_sizes),
                ],
            ),
        ],
    )
}

fn medium(view: &ViewData) -> Node {
    row(
        props!(
            background: color::BACKGROUND,
            cross_align: CrossAlign::Center,
            flex: 1.0
        ),
        [
            col(
                props!(width: 319.0, height: 238.0),
                [difficulty_panel(view, Some(deck_chart(287.0, 42.0)), true)],
            ),
            col(
                props!(width: 1.0, height: 224.0, background: color::BORDER),
                [],
            ),
            col(
                props!(height: 238.0, flex: 1.0),
                [
                    col(props!(height: 128.0), [hashprice_panel(view)]),
                    parts::divider(),
                    price_panel(view, None),
                ],
            ),
        ],
    )
}

fn large(view: &ViewData) -> Node {
    col(
        props!(background: color::BACKGROUND, flex: 1.0),
        [
            col(
                props!(height: 326.0),
                [difficulty_panel(view, Some(deck_chart(606.0, 76.0)), true)],
            ),
            parts::divider(),
            hashprice_panel(view),
        ],
    )
}

fn full(view: &ViewData) -> Node {
    row(
        props!(
            background: color::BACKGROUND,
            padding: 16.0,
            gap: 24.0,
            flex: 1.0
        ),
        [
            col(
                props!(width: FULL_COLUMN_WIDTH, gap: parts::GAP),
                [
                    col(
                        props!(height: 312.0),
                        [parts::bordered([difficulty_panel(
                            view,
                            Some(deck_chart(FULL_CHART_WIDTH, 76.0)),
                            true,
                        )])],
                    ),
                    parts::bordered([hashprice_panel(view)]),
                ],
            ),
            col(
                props!(flex: 1.0),
                [
                    col(props!(height: FULL_STATS_INSET), []),
                    network_stats(view),
                    col(props!(height: FULL_STATS_INSET), []),
                ],
            ),
            col(
                props!(width: FULL_COLUMN_WIDTH, gap: parts::GAP),
                [
                    parts::bordered([price_panel(view, Some(deck_chart(FULL_CHART_WIDTH, 98.0)))]),
                    parts::bordered([hashrate_panel(view)]),
                ],
            ),
        ],
    )
}

#[must_use]
pub fn bitcoin_mining_view(view: &ViewData) -> Node {
    let root = match view.bucket {
        SizeBucket::Small => small(view),
        SizeBucket::Bmm101 => bmm101(view),
        SizeBucket::Medium => medium(view),
        SizeBucket::Large => large(view),
        SizeBucket::Full => full(view),
    };
    match view.status {
        Status::Ready => root,
        Status::Stale(last_success) => with_stale_overlay(
            root,
            SystemTime {
                unix_secs: last_success,
            },
            ViewportShape::Rectangular,
        ),
        Status::Failed => {
            with_error_overlay(root, "Bitcoin data unavailable", ViewportShape::Rectangular)
        }
        Status::RateLimited => with_overlay(
            root,
            tag(
                TagKind::Warning,
                TagIcon::Default,
                text(
                    "Rate limited — retrying in 10 min",
                    style!(size: 12, color: ORANGE_40),
                ),
            ),
            ViewportShape::Rectangular,
        ),
    }
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::wasm_test;

    use super::*;
    use crate::screens::fixtures;

    #[wasm_test]
    fn loading_value_keeps_muted_presentation() {
        let loading: Availability<()> = Availability::Unavailable;

        assert_eq!(
            availability_value(&loading, |()| None::<String>),
            DisplayValue::Loading
        );
        assert_eq!(
            DisplayValue::Loading.into_text_and_color(),
            (parts::LOADING.to_owned(), color::LABEL)
        );
    }

    #[wasm_test]
    fn absent_value_uses_not_available_placeholder() {
        let failed: Availability<()> = Availability::Failed;

        assert_eq!(
            availability_value(&failed, |()| None).into_text_and_color(),
            (parts::NOT_AVAILABLE.to_owned(), color::ABSENT)
        );
    }

    /// The colours of the 2 px strokes under `node`:
    /// chart lines, not their 1 px grid.
    fn line_colors(node: &Node, out: &mut Vec<Color>) {
        if let Node::Column(_, children) | Node::Row(_, children) = node {
            for child in children {
                line_colors(child, out);
            }
        }
        if let Node::Canvas { draws, .. } = node {
            out.extend(draws.iter().filter_map(|draw| {
                let Draw::Path {
                    paint: PathPaint::Stroke { color, width, .. },
                    ..
                } = draw
                else {
                    return None;
                };
                (*width > 1.5).then_some(*color)
            }));
        }
    }

    #[wasm_test]
    fn a_hashrate_fall_too_small_to_show_draws_its_line_as_its_badge_reads() {
        let mut view = fixtures::healthy(SizeBucket::Full);
        let Availability::Available(history) = &mut view.data.day_history else {
            panic!("BUG: the healthy fixture has a day's history");
        };
        history.hashrate = Series {
            values: vec![100.0, 99.996],
        };
        let mut colors = Vec::new();
        line_colors(&hashrate_panel(&view), &mut colors);
        assert_eq!(colors, [color::UP], "the badge reads an unsigned `0.0%`");
    }

    #[wasm_test]
    fn a_price_line_reads_the_way_its_24h_badge_does() {
        let mut view = fixtures::healthy(SizeBucket::Full);
        let Availability::Available(history) = &mut view.data.day_history else {
            panic!("BUG: the healthy fixture has a day's history");
        };
        history.price = Series {
            values: vec![100.0, 90.0],
        };
        let Availability::Available(stats) = &mut view.data.price_stats else {
            panic!("BUG: the healthy fixture has price stats");
        };
        stats.change_24h_percent = Some(2.5);
        let mut colors = Vec::new();
        line_colors(
            &price_panel(&view, Some(deck_chart(FULL_CHART_WIDTH, 120.0))),
            &mut colors,
        );
        assert_eq!(
            colors,
            [color::UP],
            "the badge reads a rise over a history that falls"
        );
    }

    const VALUE_SIZES: parts::ValueSizes = parts::ValueSizes {
        number: 40,
        unit: 20,
    };

    /// The spans of a present primary value's one paragraph.
    fn primary_spans(quantity: Quantity) -> Vec<Span> {
        let Node::Column(_, content) = primary_value(
            &Availability::Available(()),
            |()| Some(quantity),
            VALUE_SIZES,
        ) else {
            panic!("BUG: a primary value is boxed in a column");
        };
        let Some(Node::Paragraph { spans, .. }) = content.into_iter().next() else {
            panic!("BUG: a present value renders as one paragraph");
        };
        spans
    }

    #[wasm_test]
    fn a_scaled_value_sets_its_suffix_apart_on_the_number_line() {
        let spans = primary_spans(Quantity::Scaled {
            number: "142.3".to_owned(),
            unit: "T",
        });

        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].text.as_str(), spans[0].size), ("142.3", None));
        assert_eq!(
            (spans[1].text.as_str(), spans[1].size, spans[1].color),
            (
                format!("{}T", typography::NBSP).as_str(),
                Some(20),
                Some(color::LABEL)
            )
        );
    }

    #[wasm_test]
    fn a_written_hashprice_keeps_its_unit_and_what_it_is_per_in_the_label_voice() {
        let written = parts::hashprice(56.2).expect("BUG: a hashprice is written");
        let spans = primary_spans(Quantity::Figure(written.clone()));

        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, written.to_string());
        let unit = written
            .after
            .as_ref()
            .expect("BUG: English writes a rate after the digits");
        for span in &spans {
            let in_number_voice = span.text == written.digits || span.text == unit.gap;
            assert_eq!(
                (span.size, span.color),
                if in_number_voice {
                    (None, None)
                } else {
                    (Some(20), Some(color::LABEL))
                },
                "{:?}",
                span.text
            );
        }
        assert!(
            written.before.is_none()
                && unit.text.as_str().starts_with("USD")
                && unit.text.as_str().contains("/PH"),
            "the dollars stay one unit with what they are per: {written:?}"
        );
    }

    /// The top row of the BMM101 layout: the title-and-value column and the chart beside it.
    fn bmm101_top_row(view: &ViewData) -> (Vec<Node>, Node) {
        let Node::Column(_, blocks) = bitcoin_mining_view(view) else {
            panic!("BUG: the BMM101 root must be a column");
        };
        let Some(Node::Row(_, top)) = blocks.first() else {
            panic!("BUG: the BMM101 layout must open with the difficulty row");
        };
        let (Some(Node::Column(_, left)), Some(chart)) = (top.first(), top.get(1)) else {
            panic!("BUG: the difficulty row must hold the value column and the chart");
        };
        (left.clone(), chart.clone())
    }

    #[wasm_test]
    fn bmm101_runs_the_chart_beside_the_value_with_its_span_drawn_in_its_corner() {
        let (left, chart) = bmm101_top_row(&fixtures::healthy(SizeBucket::Bmm101));

        let Some(Node::Row(_, title)) = left.first() else {
            panic!("BUG: the value column must open with the title");
        };
        let Some(Node::Canvas { props, .. }) = title.first() else {
            panic!("BUG: the title must lead with its icon");
        };
        assert_eq!(props.width, 16.0);
        let Node::Canvas { props, draws, .. } = chart else {
            panic!("BUG: a drawn history is a canvas");
        };
        assert_eq!((props.width, props.height), (253.0, 78.0));
        // The label is the canvas's last draw: over the line, and on the one text path
        // the host outlines, so the outline it asks for is the outline it gets.
        let Some(Draw::Text { x, y, text, style }) = draws.last() else {
            panic!("BUG: the span label must be drawn last, over the line");
        };
        assert_eq!((text.as_str(), *x, *y), ("1 year", 253.0 - 4.0, 5.0));
        assert_eq!(style.align, TextAlign::Right);
        assert!(
            style.outline_width > 0.0 && style.outline_color != TRANSPARENT,
            "the label is outlined to read where the line peaks under it"
        );
    }

    #[wasm_test]
    fn bmm101_stacks_both_adjustments_then_the_hash_price() {
        let Node::Column(_, blocks) = bitcoin_mining_view(&fixtures::healthy(SizeBucket::Bmm101))
        else {
            panic!("BUG: the BMM101 root must be a column");
        };

        let labels: Vec<String> = blocks.iter().filter_map(first_text).collect();
        assert_eq!(
            labels,
            [
                "Bitcoin Difficulty",
                "Prev Adjust",
                "Next Adjust",
                "Hash Price"
            ]
        );
    }

    /// The first run of text under `node`, in tree order — a block's label,
    /// with its non-breaking spaces read as plain ones.
    fn first_text(node: &Node) -> Option<String> {
        match node {
            Node::Paragraph { spans, .. } => spans
                .first()
                .map(|span| span.text.replace(typography::NBSP, " ")),
            Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
                children.iter().find_map(first_text)
            }
            _ => None,
        }
    }

    /// Each live time under `node`, in tree order: its anchor and its clamp.
    fn live_times(node: &Node) -> Vec<(i64, RelTimeClamp)> {
        match node {
            Node::RelTime { anchor, clamp, .. } => vec![(*anchor, *clamp)],
            Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) => {
                children.iter().flat_map(live_times).collect()
            }
            _ => Vec::new(),
        }
    }

    #[wasm_test]
    fn the_adjustments_are_anchored_when_they_fall() {
        assert_eq!(
            live_times(&bitcoin_mining_view(&fixtures::healthy(SizeBucket::Bmm101))),
            [
                (-722_787, RelTimeClamp::ElapsedOnly),
                (777_600, RelTimeClamp::RemainingOnly),
            ],
            "the last adjustment 1 293 blocks of 9 min 19 s before the fixture's clock zero, \
             the next when estimated, nine days after it"
        );
    }

    #[wasm_test]
    fn bmm101_keeps_the_chart_box_while_history_loads() {
        let (_, chart) = bmm101_top_row(&fixtures::loading(SizeBucket::Bmm101));

        let Node::Column(props, _) = chart else {
            panic!("BUG: a loading history must keep its box");
        };
        assert_eq!((props.width, props.height), (253.0, 78.0));
    }

    #[wasm_test]
    fn full_insets_the_stats_column_from_the_cards_edges() {
        let Node::Row(_, columns) = bitcoin_mining_view(&fixtures::healthy(SizeBucket::Full))
        else {
            panic!("BUG: the Full root must be a row of columns");
        };
        let Some(Node::Column(_, middle)) = columns.get(1) else {
            panic!("BUG: the stats column sits between the card columns");
        };

        let (Some(Node::Column(top, _)), Some(Node::Column(bottom, _))) =
            (middle.first(), middle.last())
        else {
            panic!("BUG: the stats column is bracketed by two spacers");
        };
        assert_eq!((top.height, bottom.height), (16.0, 16.0));
        assert_eq!(
            first_text(&middle[1]).as_deref(),
            Some("Avg. Fees per Block")
        );
    }
}
