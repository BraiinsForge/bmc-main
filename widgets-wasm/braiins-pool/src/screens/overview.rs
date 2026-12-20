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

//! The Overview (Data) screen: one thin layout per design size, composing
//! the shared fragments.

use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::{BitcoinAmount, Currency, CurrencyDisplay, Money};
use bmc_wasm_sdk::*;

use crate::model::{PoolData, SizeBucket};
use crate::screens::parts::{self, TitleSize, color, font, space};
use crate::screens::plot::{self, ChartSpec, DECK_TICKS};

/// Everything the Overview screen shows; the wasm side fills it from live
/// state, the storybook from fixtures.
#[derive(Clone, Debug)]
pub struct OverviewViewData {
    pub bucket: SizeBucket,
    /// The viewport in pixels: canvas draw lists bake absolute coordinates,
    /// so chart dimensions are computed from it at build time.
    pub width: f32,
    pub height: f32,
    /// The bound account's operator-given name; `None` renders the
    /// missing-account placeholder state.
    pub account: Option<String>,
    /// Where the placeholder state sends the operator to bind one.
    pub bind_hint: parts::BindHint,
    pub worker_states: bool,
    pub data: PoolData,
}

/// How wide each loading bar runs, in average glyphs — tuned to the run
/// it stands in for, not that run's character count.
mod chars {
    /// Stands in for "500,0 PH/s".
    pub const HASHRATE: f32 = 8.0;
    /// Stands in for "₿0,17046800".
    pub const REWARD: f32 = 11.0;
    /// Stands in for "Last payout: ₿0,00038000".
    pub const LAST_PAYOUT: f32 = 17.0;
}

/// The fixed blocks in the frames' budgets; whatever is left over goes
/// to the chart, which needs a definite size to bake its draw list.
mod budget {
    /// The header line: with the frame padding and gap it puts content at
    /// y = 64, as designed.
    pub const HEADER: f32 = 40.0;
    /// The Fullscreen tiles row: a `STAT_ROOMY` stack and the card's pads,
    /// the sum [`L_TILES`] is for the Large frame's tighter gaps.
    /// Fixed, so the slack lands in the chart rather than under stacks
    /// with nothing to put there.
    pub const FULL_TILES: f32 = 132.0;
    pub const FULL_WORKERS_W: f32 = 193.0;
    /// The Large frame's payout card (two body lines and the meter, with
    /// pads and gaps) and its tiles row (label/value/sub with theirs).
    pub const L_PAYOUT: f32 = 104.0;
    pub const L_TILES: f32 = 124.0;
    /// The Medium frame's three columns, sized to their runs, not their content.
    /// Each run has a bound: an SI-scaled mantissa beside its unit,
    /// eight decimals of bitcoin with its sign and the gap a language parts them by,
    /// and a count that condenses past four digits,
    /// so no column can borrow width off its neighbour and wrap it,
    /// which is what a longer reward did to the hashrate label.
    ///
    /// The hashrate width is a cap, not a fixed size: the column flexes up
    /// to it, and gives back the 2 px the band's 620 px design width lacks.
    pub const M_HASHRATE_W: f32 = 174.0;
    pub const M_REWARD_W: f32 = 224.0;
    pub const M_WORKERS_W: f32 = 160.0;
}

const SPARKLINE: ChartSpec = ChartSpec {
    left_gutter: 0.0,
    right_gutter: 0.0,
    hashrate_ticks: false,
    workers_ticks: false,
    x_band: None,
    solid_baseline: false,
    grid_steps: 2,
    ticks: DECK_TICKS,
    marker_size: None,
};

/// Medium's design frame width, from the band table in `model`.
const MEDIUM_DESIGN_W: f32 = 620.0;

/// The Overview screen for one widget viewport.
#[must_use]
pub fn overview_view(view: &OverviewViewData) -> Node {
    if view.account.is_none() {
        return state_frame(
            view.bucket,
            None,
            parts::unbound_body(view.bucket, view.width, &view.bind_hint),
        );
    }
    if view.data.access_denied {
        // The account joins the header where the normal layouts show it.
        let account = match view.bucket {
            SizeBucket::Small => None,
            SizeBucket::Medium | SizeBucket::Large | SizeBucket::Full | SizeBucket::Bmm101 => {
                view.account.as_deref()
            }
        };
        return state_frame(view.bucket, account, parts::denied_body(view.bucket));
    }
    match view.bucket {
        SizeBucket::Small => small(view),
        SizeBucket::Bmm101 => bmm101(view),
        // Below Medium's 620 px design frame the two stat columns
        // and the workers card have to wrap to fit.
        // The layout drawn for a narrow frame carries it whole instead.
        SizeBucket::Medium if view.width < MEDIUM_DESIGN_W => small(view),
        SizeBucket::Medium => medium(view),
        SizeBucket::Large => large(view),
        SizeBucket::Full => full(view),
    }
}

fn frame(children: Vec<Node>) -> Node {
    col(
        props!(padding: space::PADDING, gap: space::GAP, background: color::BG, flex: 1.0),
        children,
    )
}

fn header(account: Option<&str>) -> Node {
    row(
        props!(height: budget::HEADER, cross_align: CrossAlign::Center),
        [parts::header_left(account, TitleSize::DECK)],
    )
}

/// A state's body under its frame's header.
fn state_frame(bucket: SizeBucket, account: Option<&str>, body: Node) -> Node {
    if bucket == SizeBucket::Bmm101 {
        return parts::bmm101_frame(account, body);
    }
    frame(vec![header(account), body])
}

/// A single centered hashrate hero, no card.
fn small(view: &OverviewViewData) -> Node {
    frame(vec![
        header(None),
        narrow_hero(view, font::BODY, font::BODY),
    ])
}

/// Small's hero in BMM101's frame and type.
fn bmm101(view: &OverviewViewData) -> Node {
    parts::bmm101_frame(
        view.account.as_deref(),
        narrow_hero(view, font::bmm101::BODY, font::bmm101::SUB),
    )
}

/// The hashrate between its label and 5m sub, centered in what the header leaves.
fn narrow_hero(view: &OverviewViewData, label_size: u32, sub_size: u32) -> Node {
    let written = parts::hashrate_figure(&view.data.hashrate_5m);
    let slot = parts::Slot::new(
        written.as_ref().map(parts::Shown::Figure),
        &view.data.hashrate_5m,
    );
    let hero = match slot {
        parts::Slot::Value(value) => parts::hero_value(value, label_size),
        parts::Slot::Loading => parts::skeleton_value(chars::HASHRATE, font::HERO),
        parts::Slot::Unavailable => {
            parts::absent_value(parts::callout::UNAVAILABLE, font::HERO, label_size)
        }
    };
    let mut lines = vec![parts::label(HASHRATE_LABEL, label_size), hero];
    // The sub qualifies a value, so it goes where there is one to qualify.
    if !matches!(slot, parts::Slot::Unavailable) {
        lines.push(parts::label("5m Average", sub_size));
    }
    center(
        props!(flex: 1.0),
        [col(
            props!(gap: 12.0, cross_align: CrossAlign::Center),
            lines,
        )],
    )
}

/// Borderless stat blocks beside a compact workers card; the card centers
/// on the whole frame height, so the columns split before the header.
fn medium(view: &OverviewViewData) -> Node {
    let left = col(
        props!(gap: space::GAP, flex: 1.0),
        vec![
            header(view.account.as_deref()),
            // Center the stats in the space under the header instead of
            // packing them against it.
            col(
                props!(flex: 1.0, justify_content: Justify::Center),
                [row(
                    props!(gap: space::PADDING),
                    [
                        col(
                            props!(flex: 1.0, max_width: budget::M_HASHRATE_W),
                            [hashrate_block(&view.data, None, parts::STAT_OPEN)],
                        ),
                        col(
                            props!(width: budget::M_REWARD_W),
                            [reward_block(&view.data, parts::STAT_OPEN)],
                        ),
                    ],
                )],
            ),
        ],
    );
    let mut cells = vec![left];
    if view.worker_states {
        cells.push(col(
            props!(width: budget::M_WORKERS_W, justify_content: Justify::Center),
            [parts::card(
                parts::CARD_M,
                parts::workers_panel(&view.data.workers, &parts::WORKERS_COMPACT),
            )],
        ));
    }
    col(
        props!(padding: space::PADDING, background: color::BG, flex: 1.0),
        [row(props!(gap: space::PADDING, flex: 1.0), cells)],
    )
}

/// Full-width payout card, two stat cards, and a bare sparkline.
fn large(view: &OverviewViewData) -> Node {
    let content_w = view.width - 2.0 * space::PADDING;
    let content_h = view.height - 2.0 * space::PADDING - budget::HEADER - space::GAP;
    let spark_h = content_h - budget::L_PAYOUT - budget::L_TILES - 2.0 * space::GAP;
    let mut rows = vec![
        header(view.account.as_deref()),
        // Natural height, unlike the fill-to-row tiles below it.
        parts::card(
            parts::CardSpec {
                fill: false,
                ..parts::CARD_L
            },
            payout_body(&view.data, parts::STAT_TIGHT),
        ),
        row(
            props!(gap: space::GAP, height: budget::L_TILES, cross_align: CrossAlign::Stretch),
            [
                col(
                    props!(flex: 1.0),
                    [parts::card(
                        parts::CARD_L,
                        hashrate_block(&view.data, Some(color::HASHRATE), parts::STAT_TIGHT),
                    )],
                ),
                col(
                    props!(flex: 1.0),
                    [parts::card(
                        parts::CARD_L,
                        reward_block(&view.data, parts::STAT_TIGHT),
                    )],
                ),
            ],
        ),
    ];
    rows.push(match view.data.hashrate_history.as_option() {
        Some(history) => plot::line_chart(
            history,
            None,
            content_w,
            spark_h,
            &SPARKLINE,
            &plot::XLabels::default(),
            &[],
        ),
        None => parts::placeholder(
            &view.data.hashrate_history,
            parts::absent_block(content_w, spark_h, parts::callout::HISTORY, font::BODY),
            parts::skeleton_block(content_w, spark_h),
        ),
    });
    frame(rows)
}

/// Carded tiles row, the chart section, and the roomy workers card.
fn full(view: &OverviewViewData) -> Node {
    let content_w = view.width - 2.0 * space::PADDING;
    let content_h = view.height - 2.0 * space::PADDING - budget::HEADER - space::GAP;
    let main_w = if view.worker_states {
        content_w - budget::FULL_WORKERS_W - space::GAP
    } else {
        content_w
    };
    let tiles_h = budget::FULL_TILES;
    let chart_h = content_h - tiles_h - space::GAP;

    let tiles = row(
        props!(gap: space::GAP, height: tiles_h, cross_align: CrossAlign::Stretch),
        [
            col(
                props!(flex: 1.0),
                [parts::card(
                    parts::CARD_FULL_TILE,
                    hashrate_block(&view.data, Some(color::HASHRATE), parts::STAT_ROOMY),
                )],
            ),
            col(
                props!(width: 440.0),
                [parts::card(
                    parts::CARD_FULL_TILE,
                    payout_body(&view.data, parts::STAT_ROOMY),
                )],
            ),
            col(
                props!(flex: 1.0),
                [parts::card(
                    parts::CARD_FULL_TILE,
                    reward_block(&view.data, parts::STAT_ROOMY),
                )],
            ),
        ],
    );

    let mut main = vec![tiles];
    if let Some(history) = view.data.hashrate_history.as_option() {
        let workers_history = view
            .worker_states
            .then(|| view.data.workers_history.as_option())
            .flatten();
        let spec = ChartSpec {
            left_gutter: 60.0,
            right_gutter: 72.0,
            hashrate_ticks: true,
            workers_ticks: workers_history.is_some(),
            x_band: None,
            solid_baseline: true,
            grid_steps: 3,
            ticks: DECK_TICKS,
            marker_size: None,
        };
        main.push(plot::line_chart(
            history,
            workers_history,
            main_w,
            chart_h,
            &spec,
            &plot::XLabels::default(),
            &[],
        ));
    } else {
        main.push(parts::placeholder(
            &view.data.hashrate_history,
            parts::absent_block(main_w, chart_h, parts::callout::HISTORY, font::BODY),
            parts::skeleton_block(main_w, chart_h),
        ));
    }

    let main_col = col(
        props!(gap: space::GAP, width: main_w, height: content_h),
        main,
    );
    let mut cells = vec![main_col];
    if view.worker_states {
        cells.push(col(
            props!(width: budget::FULL_WORKERS_W),
            [parts::card(
                parts::CARD_FULL_WORKERS,
                parts::workers_panel(&view.data.workers, &parts::WORKERS_ROOMY),
            )],
        ));
    }
    frame(vec![
        header(view.account.as_deref()),
        row(props!(gap: space::GAP, height: content_h), cells),
    ])
}

/// The title over every hashrate slot.
/// The SI unit rides with the value, so the title holds still as the scale moves.
const HASHRATE_LABEL: &str = "Hashrate";

/// A bitcoin amount behind its sign, down to the satoshi: "₿0.17046800".
fn bitcoin(amount: BitcoinAmount) -> Option<String> {
    Money::from(amount)
        .figure(CurrencyDisplay::Symbol, Currency::Bitcoin.decimals())
        .format_text()
}

/// The hashrate stat block, dot-led in the layouts that pair it with the
/// chart's own legend colour.
fn hashrate_block(data: &PoolData, dot: Option<Color>, gaps: parts::StatGaps) -> Node {
    let written = parts::hashrate_figure(&data.hashrate_5m);
    parts::stat_block(
        dot,
        HASHRATE_LABEL,
        parts::Slot::new(
            written.as_ref().map(parts::Shown::Figure),
            &data.hashrate_5m,
        ),
        Some("5m Average"),
        gaps,
        chars::HASHRATE,
    )
}

fn reward_block(data: &PoolData, gaps: parts::StatGaps) -> Node {
    match data.rewards.as_option() {
        Some(rewards) => {
            let btc = bitcoin(rewards.today_btc);
            let usd = Money::new(rewards.today_usd, Currency::UsDollar)
                .figure(CurrencyDisplay::Code, Currency::UsDollar.decimals())
                .format_text()
                .map(|usd| fmt!("≈ {}", usd.as_str()));
            parts::stat_block(
                None,
                "Today’s Reward",
                parts::Slot::new(btc.as_deref().map(parts::Shown::Text), &data.rewards),
                // An answer the language cannot write leaves the line empty, not loading.
                Some(usd.as_deref().unwrap_or_default()),
                gaps,
                chars::REWARD,
            )
        }
        None => parts::stat_block(
            None,
            "Today’s Reward",
            parts::Slot::new(None, &data.rewards),
            None,
            gaps,
            chars::REWARD,
        ),
    }
}

/// "Next Payout in ~" with a self-updating remaining time, the progress
/// meter, and the last completed payout's amount.
fn payout_body(data: &PoolData, gaps: parts::StatGaps) -> Node {
    let payout = data.next_payout.as_option();
    let title = match payout.and_then(|p| p.estimate_at) {
        // The reltime label carries its own "in" prefix (RemainingOnly).
        Some(estimate_at) => row(
            props!(cross_align: CrossAlign::End),
            [
                parts::label("Next Payout ", font::BODY),
                relative_time_live(
                    SystemTime {
                        unix_secs: estimate_at,
                    },
                    RelTimeFormat {
                        length: RelTimeLength::Long,
                        segments: RelTimeSegments::Single,
                        breaks: RelTimeBreaks::Anywhere,
                    },
                    RelTimeClamp::RemainingOnly,
                    style!(size: font::BODY, weight: FontWeight::SEMIBOLD, color: color::TEXT, line_height: 1.0)
                        .into(),
                ),
            ],
        ),
        None => parts::label("Next Payout", font::BODY),
    };
    // Every line keeps its slot while loading, so the card never reflows
    // as the sources land one by one. A skeleton stands for a source still
    // to answer; one that answered empty — or failed — says so outright,
    // with the title gap folded into its slot [`parts::absent_meter`],
    // so the stack gets that gap zeroed to keep the footer in place.
    let stated = |callout: &str| {
        (
            parts::absent_meter(callout, gaps),
            parts::StatGaps {
                label_value: 0.0,
                ..gaps
            },
        )
    };
    let (meter, gaps) = match payout.map(|p| p.progress_pct) {
        Some(Some(pct)) => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a 0–100 percentage is exact in f32"
            )]
            let fraction = (pct / 100.0).clamp(0.0, 1.0) as f32;
            (parts::meter_row(fraction), gaps)
        }
        Some(None) => stated("No payout scheduled"),
        None if data.next_payout.failed() => stated(parts::callout::UNAVAILABLE),
        None => (parts::skeleton_meter(), gaps),
    };
    let last_line = match data.payouts.as_option() {
        Some(payouts) => match payouts.last().map(|payout| bitcoin(payout.amount_btc)) {
            Some(Some(amount)) => parts::text_run(
                vec![
                    span("Last payout: ", ()),
                    span(
                        amount,
                        style!(weight: FontWeight::SEMIBOLD, color: color::TEXT),
                    ),
                ],
                font::BODY,
            ),
            Some(None) => parts::absent(parts::callout::LAST_PAYOUT, font::BODY),
            None => parts::absent("No payouts yet", font::BODY),
        },
        None => parts::placeholder(
            &data.payouts,
            parts::absent(parts::callout::LAST_PAYOUT, font::BODY),
            parts::skeleton(chars::LAST_PAYOUT, font::BODY),
        ),
    };
    parts::stat_stack(title, meter, last_line, gaps)
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::typography::NBSP;
    use bmc_wasm_sdk::wasm_test;

    use super::*;
    use crate::screens::fixtures;
    use crate::screens::tree::texts;

    const BMM101_HEADER: [&str; 4] = ["Braiins Pool", "(", "user.braiins", ")"];

    #[wasm_test]
    fn the_bmm101_hero_reads_top_down_under_the_designed_header() {
        let view = fixtures::sample_overview(SizeBucket::Bmm101, true, 5.0);
        assert_eq!(
            texts(&overview_view(&view)),
            [
                BMM101_HEADER.as_slice(),
                &["Hashrate", &format!("500,0{NBSP}PH/s"), "5m Average"]
            ]
            .concat()
        );
    }

    #[wasm_test]
    fn the_reward_reads_in_bitcoin_and_its_estimate_in_dollars() {
        let view = fixtures::sample_overview(SizeBucket::Large, true, 5.0);
        let texts = texts(&overview_view(&view));
        for expected in [
            "₿0,17046800".to_owned(),
            fmt!("≈ USD{}10,04", NBSP),
            "Last payout: ₿0,00038000".to_owned(),
        ] {
            assert!(texts.contains(&expected), "{expected} in {texts:?}");
        }
    }

    #[wasm_test]
    fn a_denied_bmm101_key_names_its_account_in_the_designed_header() {
        let view = fixtures::sample_overview_denied(SizeBucket::Bmm101);
        assert_eq!(
            texts(&overview_view(&view)),
            [
                BMM101_HEADER.as_slice(),
                &["Access denied", "Check the API key's permissions"]
            ]
            .concat()
        );
    }
}
