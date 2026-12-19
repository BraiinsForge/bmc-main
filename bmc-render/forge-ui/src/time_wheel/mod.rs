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

//! The time wheel: the hour and the minute on two wheels, each between a ▲ and a ▼.
//!
//! It only draws: the caller keeps the time, steps it, and rolls the wheels under the finger.

#[cfg(test)]
mod tests;

use bmc_ui::{
    Color, CrossAlign, Draw, FontWeight, Node, SvgId, TextAlign, TextStyle, VerticalAlign, canvas,
    col, props, row, touchable,
};

use crate::Theme;
use crate::layout::{over_the_whole, space};
use crate::paint::{centred_text, glyph, rounded_rect};
use crate::shape::{RADIUS_LARGE, Radii, pill};
use crate::state::{ChoiceLook, Toggle};
use crate::typography::TypeRole;

/// One row of a wheel, the distance a finger moves it by one value.
pub const ROW_PITCH: f32 = 72.0;
const ROWS: f32 = 3.0;
/// A wheel's own height, between its arrows.
pub const WHEEL_HEIGHT: f32 = ROW_PITCH * ROWS;
const ARROW_HEIGHT: f32 = 48.0;
const ARROW_GAP: f32 = 12.0;
const ARROW_ICON_SIZE: f32 = 32.0;
const COLUMN_WIDTH: f32 = 152.0;
const DIGITS: TypeRole = TypeRole {
    size: 64,
    weight: FontWeight::SEMIBOLD,
};
const COLON_WIDTH: f32 = 40.0;
/// How far above the baseline a figure's middle sits, in em of Deck Sans SemiBold:
/// its figures run from 0.012 em below the baseline to 0.71 em.
const FIGURE_MIDDLE: f32 = 0.349;
/// The colon's middle: its dots run from 0.011 em below the baseline to 0.533 em,
/// lower than the figures.
const COLON_MIDDLE: f32 = 0.261;
const BAND_HEIGHT: f32 = 80.0;
const PERIOD_GAP: f32 = 24.0;
const PERIOD_WIDTH: f32 = 88.0;
const PERIOD_HEIGHT: f32 = 48.0;
/// Between the AM and the PM pill.
const PERIOD_SPACING: f32 = 8.0;
/// How strongly the rows next to the middle show;
/// the rows past them are gone, so those rolling over the wheel's edge barely show.
const NEXT_ROW: f32 = 0.3;

/// How the time reads: 0–23, or 1–12 with AM and PM.
/// The hour a component takes runs 0–23 either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock<'a> {
    H24,
    H12(Periods<'a>),
}

/// The hour as the 12 h clock reads it, 12 standing for 0.
fn twelve_hour(hour: u32) -> u32 {
    match hour % 12 {
        0 => 12,
        other => other,
    }
}

/// A half of the 12 h clock's day, which its pill sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Am,
    Pm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepField {
    Hour,
    Minute,
}

impl StepField {
    /// The value `delta` steps from `value`, wrapped around the field:
    /// 0–23 for an hour, 0–59 for a minute.
    fn wrap(self, value: u32, delta: i32) -> u32 {
        let count: u32 = match self {
            Self::Hour => 24,
            Self::Minute => 60,
        };
        let forward = delta.rem_euclid(count.cast_signed()).unsigned_abs();
        (value % count + forward) % count
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
}

/// A wheel between values: `offset` px up from its value, as far as the finger has rolled it.
/// The wheel counts the whole rows in it by [`split_roll`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub field: StepField,
    pub offset: f32,
}

/// A roll of `offset` px up: the whole rows it has passed, and what is left over.
///
/// Exactly half a row passes none, so splitting what is left over passes none again:
/// a caller that keeps the whole rows itself and hands the wheel the rest
/// selects the row the wheel draws.
#[must_use]
pub fn split_roll(offset: f32) -> (i32, f32) {
    let rows = offset / ROW_PITCH;
    let whole = (rows.abs() - 0.5).ceil().max(0.0).copysign(rows);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a roll of a few rows, saturating past i32"
    )]
    let whole_rows = whole as i32;
    (whole_rows, offset - whole * ROW_PITCH)
}

/// The 12 h clock's AM and PM pills' words, as the locale writes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Periods<'a> {
    pub am: &'a str,
    pub pm: &'a str,
}

/// The ▲ and the ▼ the arrows draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArrowIcons {
    pub up: Option<SvgId>,
    pub down: Option<SvgId>,
}

/// An arrow: which wheel it steps, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrow {
    pub field: StepField,
    pub step: Step,
}

/// A tap for [`TimeWheel::selected`] to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    /// A part tapped once, or an arrow's repeat while held:
    /// an arrow steps its wheel by one, a period pill moves the hour into its half of the day.
    Once(WheelPart),
    /// An arrow held long enough to hurry: the minutes go to the next multiple of five that way,
    /// an hour still by one.
    Fives(Arrow),
}

/// A part of the wheel that answers a touch, each under a key of its own made from the wheel's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelPart {
    /// A wheel, which a drag rolls and a tap on a row scrolls.
    Wheel(StepField),
    Arrow(Arrow),
    Period(Period),
}

impl WheelPart {
    /// Every part `clock` shows, for the caller to match its touches against.
    pub fn all(clock: &Clock<'_>) -> impl Iterator<Item = Self> {
        let fields = [StepField::Hour, StepField::Minute];
        let periods = match clock {
            Clock::H24 => [].as_slice(),
            Clock::H12(_) => [Period::Am, Period::Pm].as_slice(),
        };
        fields
            .into_iter()
            .map(Self::Wheel)
            .chain(fields.into_iter().flat_map(|field| {
                [Step::Up, Step::Down].map(|step| Self::Arrow(Arrow { field, step }))
            }))
            .chain(periods.iter().copied().map(Self::Period))
    }

    /// This part's key in the wheel keyed `wheel`, such as "editor.hour.up".
    #[must_use]
    pub fn key(self, wheel: &str) -> String {
        let field = |field| match field {
            StepField::Hour => "hour",
            StepField::Minute => "minute",
        };
        match self {
            Self::Wheel(wheel_field) => format!("{wheel}.{}", field(wheel_field)),
            Self::Arrow(Arrow {
                field: arrow_field,
                step,
            }) => {
                let way = match step {
                    Step::Up => "up",
                    Step::Down => "down",
                };
                format!("{wheel}.{}.{way}", field(arrow_field))
            }
            Self::Period(Period::Am) => format!("{wheel}.am"),
            Self::Period(Period::Pm) => format!("{wheel}.pm"),
        }
    }
}

/// The hour and the minute as two wheels of values, the chosen one on the accent's selection tint
/// across the middle, a ▲ and a ▼ around each wheel, and in 12 h the AM and PM pills beside them.
/// The arrows are bare chevrons, filled only while pressed.
/// It only draws: the caller keeps the time, steps it, and moves the wheels under the finger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeWheel<'a> {
    /// 0–23 in both clocks.
    pub hour: u32,
    pub minute: u32,
    pub clock: Clock<'a>,
    /// The wheel's own key, which each of its parts' keys is made from.
    pub key: &'a str,
    pub icons: ArrowIcons,
    /// The arrow under the finger, lit in the accent.
    pub pressed: Option<Arrow>,
    pub roll: Option<Roll>,
}

impl TimeWheel<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        let band_width = 2.0 * COLUMN_WIDTH + COLON_WIDTH;
        let mut band = rounded_rect(
            0.0,
            (WHEEL_HEIGHT - BAND_HEIGHT) / 2.0,
            band_width,
            BAND_HEIGHT,
            Radii::new(RADIUS_LARGE),
            theme.accent.selection_tint(&theme.scheme),
        );
        band.push(on_middle(
            ":",
            (COLUMN_WIDTH + COLON_WIDTH / 2.0, WHEEL_HEIGHT / 2.0),
            COLON_MIDDLE,
            DIGITS.style(theme.accent.primary),
        ));
        let wheels = col(
            props!(width: band_width, height: WHEEL_HEIGHT),
            [
                canvas(over_the_whole(), band),
                row(
                    props!(inset_left: 0.0, inset_top: 0.0),
                    [
                        self.column(theme, StepField::Hour),
                        space(COLON_WIDTH),
                        self.column(theme, StepField::Minute),
                    ],
                ),
            ],
        );
        let mut parts = vec![col(
            props!(gap: ARROW_GAP),
            [
                self.arrow_row(theme, Step::Up),
                wheels,
                self.arrow_row(theme, Step::Down),
            ],
        )];
        if let Clock::H12(periods) = self.clock {
            parts.push(space(PERIOD_GAP));
            parts.push(col(
                props!(gap: PERIOD_SPACING),
                [
                    self.period(theme, periods, Period::Am),
                    self.period(theme, periods, Period::Pm),
                ],
            ));
        }
        row(props!(cross_align: CrossAlign::Center), parts)
    }

    /// The AM or the PM pill, filled in the accent while the hour falls in its half of the day.
    fn period(&self, theme: &Theme, periods: Periods<'_>, period: Period) -> Node {
        let label = match period {
            Period::Am => periods.am,
            Period::Pm => periods.pm,
        };
        let current = if self.shown(StepField::Hour) < 12 {
            Period::Am
        } else {
            Period::Pm
        };
        let ChoiceLook { fill, ink, weight } = Toggle::from(period == current).choice_look(theme);
        let mut draws = rounded_rect(
            0.0,
            0.0,
            PERIOD_WIDTH,
            PERIOD_HEIGHT,
            Radii::new(pill(PERIOD_HEIGHT)),
            fill,
        );
        draws.push(centred_text(
            label,
            (PERIOD_WIDTH / 2.0, PERIOD_HEIGHT / 2.0),
            TypeRole {
                weight,
                ..TypeRole::CAPTION
            }
            .style(ink),
        ));
        touchable(
            &WheelPart::Period(period).key(self.key),
            props!(width: PERIOD_WIDTH, height: PERIOD_HEIGHT),
            draws,
        )
    }

    fn arrow_row(&self, theme: &Theme, step: Step) -> Node {
        let icon = match step {
            Step::Up => self.icons.up,
            Step::Down => self.icons.down,
        };
        let arrow = |field| Arrow { field, step };
        row(
            props!(),
            [
                self.arrow(theme, arrow(StepField::Hour), icon),
                space(COLON_WIDTH),
                self.arrow(theme, arrow(StepField::Minute), icon),
            ],
        )
    }

    /// A chevron, touchable over the whole pill it fills while pressed;
    /// in the light accent while its wheel rolls.
    fn arrow(&self, theme: &Theme, arrow: Arrow, icon: Option<SvgId>) -> Node {
        let mut draws = Vec::new();
        let ink = if self.pressed == Some(arrow) {
            draws.extend(rounded_rect(
                0.0,
                0.0,
                COLUMN_WIDTH,
                ARROW_HEIGHT,
                Radii::new(pill(ARROW_HEIGHT)),
                theme.accent.primary_container,
            ));
            theme.accent.on_primary_container
        } else if self.roll.is_some_and(|roll| roll.field == arrow.field) {
            theme.accent.primary
        } else {
            theme.scheme.on_surface_variant
        };
        draws.push(glyph(
            icon,
            (COLUMN_WIDTH / 2.0, ARROW_HEIGHT / 2.0),
            ARROW_ICON_SIZE,
            ink,
        ));
        touchable(
            &WheelPart::Arrow(arrow).key(self.key),
            props!(width: COLUMN_WIDTH, height: ARROW_HEIGHT),
            draws,
        )
    }

    /// The rows around the field's value, moved up by its roll and cut to the column by the canvas.
    fn column(&self, theme: &Theme, field: StepField) -> Node {
        let (rows, offset) = self.rolled(field);
        let ink = theme.scheme.on_surface;
        let draws = (-2_i8..=2)
            .filter_map(|row| {
                let y = WHEEL_HEIGHT / 2.0 + f32::from(row) * ROW_PITCH - offset;
                let strength = fade(((y - WHEEL_HEIGHT / 2.0) / ROW_PITCH).abs());
                (strength > 0.0).then(|| {
                    let shown = field.wrap(self.value(field), rows.saturating_add(i32::from(row)));
                    self.label(field, shown, y, ink.scale_alpha(strength))
                })
            })
            .collect::<Vec<Draw>>();
        touchable(
            &WheelPart::Wheel(field).key(self.key),
            props!(width: COLUMN_WIDTH, height: WHEEL_HEIGHT),
            draws,
        )
    }

    /// The time the wheel selects, as `(hour, minute)`: what it shows, the wheel under the finger
    /// rolled in and the minutes carried into the hour, then `tap` applied if one landed.
    #[must_use]
    pub fn selected(&self, tap: Option<Tap>) -> (u32, u32) {
        let (hour, minute) = (self.shown(StepField::Hour), self.shown(StepField::Minute));
        match tap {
            None | Some(Tap::Once(WheelPart::Wheel(_))) => (hour, minute),
            Some(
                Tap::Once(WheelPart::Arrow(Arrow { field, step }))
                | Tap::Fives(Arrow {
                    field: field @ StepField::Hour,
                    step,
                }),
            ) => moved(hour, minute, field, step.delta()),
            Some(Tap::Fives(Arrow {
                field: StepField::Minute,
                step,
            })) => {
                let past_five = (minute % 5).cast_signed();
                let delta = match (step, past_five) {
                    (Step::Up, _) => 5 - past_five,
                    (Step::Down, 0) => -5,
                    (Step::Down, _) => -past_five,
                };
                moved(hour, minute, StepField::Minute, delta)
            }
            Some(Tap::Once(WheelPart::Period(Period::Am))) => (hour % 12, minute),
            Some(Tap::Once(WheelPart::Period(Period::Pm))) => (hour % 12 + 12, minute),
        }
    }

    /// `field`'s value before its own roll; the hour carries the minutes' roll.
    fn value(&self, field: StepField) -> u32 {
        match field {
            StepField::Hour => {
                let minute_rows = self.rolled(StepField::Minute).0;
                moved(self.hour, self.minute, StepField::Minute, minute_rows).0
            }
            StepField::Minute => self.minute,
        }
    }

    /// How far `field`'s wheel has rolled: the whole rows it has passed,
    /// and what is left over, in px up from the row it stands on.
    fn rolled(&self, field: StepField) -> (i32, f32) {
        split_roll(
            self.roll
                .filter(|roll| roll.field == field)
                .map_or(0.0, |roll| roll.offset),
        )
    }

    /// The value on the band: `field`'s value with the rows its wheel has rolled past.
    fn shown(&self, field: StepField) -> u32 {
        field.wrap(self.value(field), self.rolled(field).0)
    }

    /// One value centred at `y`; a 12 h hour without its leading zero.
    fn label(&self, field: StepField, value: u32, y: f32, ink: Color) -> Draw {
        let text = match (field, self.clock) {
            (StepField::Hour, Clock::H12(_)) => twelve_hour(value).to_string(),
            (StepField::Hour, Clock::H24) | (StepField::Minute, _) => format!("{value:02}"),
        };
        on_middle(
            &text,
            (COLUMN_WIDTH / 2.0, y),
            FIGURE_MIDDLE,
            DIGITS.style(ink),
        )
    }
}

impl Step {
    fn delta(self) -> i32 {
        match self {
            Self::Up => 1,
            Self::Down => -1,
        }
    }
}

/// `(hour, minute)` moved `delta` steps of `field`:
/// minutes carry into the hour as a clock's hand does, and the day wraps either way.
fn moved(hour: u32, minute: u32, field: StepField, delta: i32) -> (u32, u32) {
    match field {
        StepField::Hour => (StepField::Hour.wrap(hour, delta), minute),
        StepField::Minute => {
            let minutes = (minute % 60).cast_signed().saturating_add(delta);
            (
                StepField::Hour.wrap(hour, minutes.div_euclid(60)),
                StepField::Minute.wrap(minute, delta),
            )
        }
    }
}

/// `text` centred across `cx` with its middle, `middle` em above its baseline, on `cy`.
/// Centring the line box instead would leave figures high and the colon low,
/// as Deck Sans's box reaches 0.22 em under the baseline.
fn on_middle(text: &str, (cx, cy): (f32, f32), middle: f32, mut style: TextStyle) -> Draw {
    style.align = TextAlign::Center;
    style.vertical_align = VerticalAlign::Baseline;
    #[expect(clippy::cast_precision_loss, reason = "a font size in px")]
    let size = style.size as f32;
    Draw::text(cx, cy + middle * size, text, style)
}

/// How strongly a row `distance` rows from the middle shows:
/// fully at the middle, [`NEXT_ROW`] one row out, nothing from two rows out.
fn fade(distance: f32) -> f32 {
    if distance < 1.0 {
        1.0 - (1.0 - NEXT_ROW) * distance
    } else {
        (NEXT_ROW * (2.0 - distance)).max(0.0)
    }
}
