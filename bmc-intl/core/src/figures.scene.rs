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

use std::sync::Arc;

use bmc_gallery::prelude::*;
use bmc_intl::figure::{
    Amount, CldrUnit, Digits, Figure, Measure, Part, Piece, Prefix, Sign, Style, Unit, Width,
};
use bmc_intl::{Intl, NumberStyle};
use bmc_shared_utils::number_format::NumberFormat;

scene_meta! { title: "Figures" }

/// The captions' column, as wide as the longest caption.
const CAPTION_WIDTH: u16 = 112;
/// Each language's column, as wide as its widest figure.
const LANGUAGE_WIDTH: u16 = 132;
const TEXT_SIZE: u32 = 14;
const CELL_PADDING: u16 = 10;
const LINE_WIDTH: u16 = 1;
const LINE: Color = GRAY_90;
/// Between the body's rows, fainter than the lines that part the columns.
const ROW_LINE: Color = GRAY_90.with_alpha(0.5);
/// Behind every second row of the body, a shade darker than the table,
/// as a lighter one would match the stage around it.
const ZEBRA: Color = BLACK.with_alpha(0.15);

/// A row: its caption, and the figures each language writes in it.
struct Sample {
    caption: &'static str,
    figures: Vec<Figure>,
}

impl Sample {
    fn new(caption: &'static str, figures: impl Into<Vec<Figure>>) -> Self {
        Self {
            caption,
            figures: figures.into(),
        }
    }
}

fn figure(value: f64, unit: Unit, digits: usize, sign: Sign) -> Figure {
    Figure {
        amount: Amount::Value(value),
        unit,
        style: Style {
            digits: Digits::Decimals(digits),
            sign,
            ..Style::default()
        },
    }
}

fn cldr(unit: CldrUnit) -> Unit {
    Unit::Measure(Part::cldr(unit).into())
}

fn currency(symbol: &str) -> Unit {
    Unit::Currency {
        symbol: symbol.to_owned(),
    }
}

fn samples(sign: Sign) -> Vec<Sample> {
    let terahash = || Part::own("H", CldrUnit::DigitalBit).prefixed(Prefix::Decimal(12));
    let narrow_watts = Figure {
        style: Style {
            width: Width::Narrow,
            sign,
            ..Style::default()
        },
        ..figure(5.0, cldr(CldrUnit::PowerWatt), 0, sign)
    };
    let below_zero = Figure {
        amount: Amount::Range {
            start: -5.0,
            end: -3.0,
        },
        ..figure(0.0, cldr(CldrUnit::TemperatureCelsius), 0, sign)
    };
    let hashrate =
        Unit::Measure(Measure::from(terahash()).per(Part::cldr(CldrUnit::DurationSecond)));
    let hashprice = Unit::Measure(
        Measure::from(Part::own("USD", CldrUnit::DigitalBit))
            .per(terahash())
            .per(Part::cldr(CldrUnit::DurationDay)),
    );
    vec![
        Sample::new("Grouped", [figure(1_234_567.8, Unit::None, 1, sign)]),
        Sample::new(
            "Gap",
            [figure(21.4, cldr(CldrUnit::TemperatureCelsius), 1, sign)],
        ),
        Sample::new("Narrow", [narrow_watts]),
        Sample::new(
            "Plural",
            [
                figure(1.0, cldr(CldrUnit::DurationDay), 0, sign),
                figure(2.0, cldr(CldrUnit::DurationDay), 0, sign),
            ],
        ),
        Sample::new("Signed range", [below_zero]),
        Sample::new("Negative money", [figure(-1_234.5, currency("$"), 2, sign)]),
        Sample::new("Letter money", [figure(0.05, currency("BTC"), 2, sign)]),
        Sample::new("Composed", [figure(95.0, hashrate, 0, sign)]),
        Sample::new("Money per", [figure(0.05, hashprice, 2, sign)]),
        Sample::new(
            "Coordinates",
            [
                figure(51.5, cldr(CldrUnit::CoordinateNorth), 1, sign),
                figure(0.1, cldr(CldrUnit::CoordinateWest), 1, sign),
            ],
        ),
    ]
}

/// The digits stand out from the pieces
/// the language sets around them.
/// One line, clipped, so a column grown too narrow shows rather than wraps.
fn written(intl: &Intl, figure: &Figure, numbers: NumberStyle) -> Node {
    let Some(affixed) = intl.figure(figure, numbers) else {
        return text("not written", style!(size: TEXT_SIZE, color: RED_50));
    };
    paragraph(
        style!(size: TEXT_SIZE, color: GRAY_50, text_overflow: TextOverflow::Clip),
        affixed.pieces().map(|piece| match piece {
            Piece::Digits(digits) => span(digits, style!(color: WHITE)),
            Piece::Sign(around)
            | Piece::Gap(around)
            | Piece::Unit(around)
            | Piece::Literal(around) => span(around, ()),
        }),
    )
}

/// Captioned rows under captioned columns of one width,
/// every cell padded and parted from the one before by a line.
struct Table {
    /// As wide as the longest row caption.
    caption_width: u16,
    /// As wide as the widest cell.
    column_width: u16,
    columns: Vec<String>,
}

impl Table {
    /// The captions' column and each other column, led by its line, every one with its padding.
    fn width(&self) -> usize {
        let padded = |width: u16| usize::from(width + 2 * CELL_PADDING);
        padded(self.caption_width)
            + self.columns.len() * (usize::from(LINE_WIDTH) + padded(self.column_width))
    }

    /// The column captions over a rule, then each row's caption
    /// and its cells, one per column, each a stack of lines.
    fn node<'a>(&self, rows: impl IntoIterator<Item = (&'a str, Vec<Vec<Node>>)>) -> Node {
        let captions = self
            .columns
            .iter()
            .flat_map(|label| [divider(), heading(self.column_width, label)]);
        let header = row(
            props!(),
            [heading(self.caption_width, "")]
                .into_iter()
                .chain(captions),
        );
        let rule = col(props!(height: f32::from(LINE_WIDTH), background: LINE), []);
        let rows = rows
            .into_iter()
            .enumerate()
            .flat_map(|(index, (label, cells))| {
                let cells = cells
                    .into_iter()
                    .flat_map(|lines| [divider(), self.cell(lines)]);
                let above = (index > 0).then(|| {
                    col(
                        props!(height: f32::from(LINE_WIDTH), background: ROW_LINE),
                        [],
                    )
                });
                let background = if index % 2 == 1 { ZEBRA } else { GRAY_100 };
                above.into_iter().chain([row(
                    props!(background: background),
                    [self.row_head(label)].into_iter().chain(cells),
                )])
            });
        col(
            props!(background: GRAY_100),
            [header, rule].into_iter().chain(rows),
        )
    }

    fn cell(&self, lines: Vec<Node>) -> Node {
        col(
            props!(padding: f32::from(CELL_PADDING), justify_content: Justify::Center),
            [col(
                props!(width: f32::from(self.column_width), gap: 2),
                lines,
            )],
        )
    }

    /// A row's caption, set against the line that parts it from its cells.
    fn row_head(&self, label: &str) -> Node {
        col(
            props!(padding: f32::from(CELL_PADDING), justify_content: Justify::Center),
            [col(
                props!(width: f32::from(self.caption_width), cross_align: CrossAlign::End),
                [caption(label)],
            )],
        )
    }
}

fn caption(label: &str) -> Node {
    text(label, style!(size: TEXT_SIZE, color: ORANGE_40))
}

/// A column's caption, padded at its sides and a little
/// above and below, so the line under the captions sits close.
fn heading(width: u16, label: &str) -> Node {
    let side = || col(props!(width: f32::from(CELL_PADDING)), []);
    col(
        props!(),
        [
            col(props!(height: 6), []),
            row(
                props!(),
                [
                    side(),
                    col(props!(width: f32::from(width)), [caption(label)]),
                    side(),
                ],
            ),
            col(props!(height: 6), []),
        ],
    )
}

/// The line ahead of a column.
fn divider() -> Node {
    col(props!(width: f32::from(LINE_WIDTH), background: LINE), [])
}

#[scene(default)]
fn figures(ctx: &mut SceneCtx, ui: &mut Ui) {
    let numbers = match ctx
        .radio(
            "Number format",
            &[
                "Follow the language",
                "1 234 567,89",
                "1,234,567.89",
                "1.234.567,89",
                "1 234 567.89",
            ],
            0,
        )
        .get()
    {
        1 => NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
        2 => NumberStyle::Fixed(NumberFormat::CommaGroupDotDecimal),
        3 => NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal),
        4 => NumberStyle::Fixed(NumberFormat::SpaceGroupDotDecimal),
        _ => NumberStyle::FollowLanguage,
    };
    let sign = if ctx.toggle("Always show the sign", false).get() {
        Sign::Always
    } else {
        Sign::Auto
    };

    let samples = samples(sign);
    let table = Table {
        caption_width: CAPTION_WIDTH,
        column_width: LANGUAGE_WIDTH,
        columns: languages().iter().map(|language| language.tag()).collect(),
    };
    let width = table.width();
    ctx.node_stage(ui, DeckSize::Flush(width, AutoH), move || {
        let intls: Vec<Arc<Intl>> = languages()
            .iter()
            .map(|language| bmc_intl::shared_formatter(*language))
            .collect();
        table.node(samples.iter().map(|sample| {
            let cells = intls
                .iter()
                .map(|intl| {
                    sample
                        .figures
                        .iter()
                        .map(|figure| written(intl, figure, numbers))
                        .collect()
                })
                .collect();
            (sample.caption, cells)
        }))
    });
}
