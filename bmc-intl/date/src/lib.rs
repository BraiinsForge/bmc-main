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

//! The shapes a date or a time of day is written in, in no language.
//!
//! Each crosses the widget boundary as its discriminant,
//! so a new one takes the next number and a shipped one keeps its own.
//!
//! It reads no CLDR, so a widget's SDK can carry the same types.

/// Which fields a date writes, each in the form its language gives it.
/// The examples are en-GB's under "Follow the language".
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, strum_macros::EnumCount)]
#[repr(u8)]
pub enum DateShape {
    /// `24/12/2025`, en-US `12/24/2025`, Chinese `2025/12/24`
    Numeric = 0,
    /// `24/12`, en-US `12/24`
    NumericDayMonth = 1,
    /// `24 Dec`
    DayMonth = 2,
    /// `24 Dec 2025`
    DayMonthYear = 3,
    /// `Wed 24 Dec`
    WeekdayDayMonth = 4,
    /// `Wed, 24 Dec 2025`, a fixed layout `Wed 24 Dec 2025`
    WeekdayDayMonthYear = 5,
    /// `Dec 2025`
    MonthYear = 6,
    /// `Wed`
    Weekday = 7,
    /// `Dec`
    Month = 8,
    /// `2025`, Chinese `2025年`
    Year = 9,
}

impl TryFrom<u32> for DateShape {
    type Error = u32;

    fn try_from(tag: u32) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Numeric),
            1 => Ok(Self::NumericDayMonth),
            2 => Ok(Self::DayMonth),
            3 => Ok(Self::DayMonthYear),
            4 => Ok(Self::WeekdayDayMonth),
            5 => Ok(Self::WeekdayDayMonthYear),
            6 => Ok(Self::MonthYear),
            7 => Ok(Self::Weekday),
            8 => Ok(Self::Month),
            9 => Ok(Self::Year),
            _ => Err(tag),
        }
    }
}

/// How much of a weekday's and a month's name a date writes,
/// both at once; numeric shapes write neither.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, strum_macros::EnumCount)]
#[repr(u8)]
pub enum NameWidth {
    /// `Wed`, `Dec`
    Abbreviated = 0,
    /// `Wednesday`, `December`
    Full = 1,
}

impl TryFrom<u32> for NameWidth {
    type Error = u32;

    fn try_from(tag: u32) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Abbreviated),
            1 => Ok(Self::Full),
            _ => Err(tag),
        }
    }
}

/// A piece of a time of day, for a caller that styles each one itself.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TimePart {
    Hour = 0,
    Minute = 1,
    /// Between the hour and the minute,
    /// or the minute and the second: `:`.
    Separator = 2,
    /// `PM`, Chinese `下午`, on a 12-hour clock only.
    DayPeriod = 3,
    /// Any other text the language writes between or after
    /// the pieces, such as English's narrow no-break space
    /// before `PM` or Chinese `时` after the hour.
    Gap = 4,
    Second = 5,
}

impl TryFrom<u8> for TimePart {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Hour),
            1 => Ok(Self::Minute),
            2 => Ok(Self::Separator),
            3 => Ok(Self::DayPeriod),
            4 => Ok(Self::Gap),
            5 => Ok(Self::Second),
            _ => Err(tag),
        }
    }
}

/// One piece of a time of day and its text: `9`, `:`, `41`, a gap, `PM`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TimePiece {
    pub part: TimePart,
    pub text: String,
}

/// A time for a screen that draws
/// its day period apart from its digits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Clock {
    /// Every piece but the day period,
    /// as the language writes them: `9:41`, Chinese `9时`.
    pub digits: String,
    /// On a 12-hour clock only.
    pub day_period: Option<DayPeriod>,
}

/// A time's `PM`, Chinese `下午`,
/// and the side of the digits it goes on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DayPeriod {
    pub text: String,
    pub side: Side,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// As Chinese writes `下午9:41`.
    Before,
    After,
}

impl Clock {
    /// `pieces` split as the device's own screens split them:
    /// the space between the digits and the day period is
    /// the screen's to draw, any other text stays with the digits.
    ///
    /// The day period goes before the digits
    /// when nothing but space precedes it.
    #[must_use]
    pub fn from_pieces(pieces: &[TimePiece]) -> Self {
        let mut digits = String::new();
        let mut day_period = None;
        for piece in pieces {
            if piece.part == TimePart::DayPeriod {
                let side = if digits.trim().is_empty() {
                    Side::Before
                } else {
                    Side::After
                };
                day_period = Some(DayPeriod {
                    text: piece.text.clone(),
                    side,
                });
            } else {
                digits.push_str(&piece.text);
            }
        }
        Self {
            digits: digits.trim().to_owned(),
            day_period,
        }
    }
}

/// How much of a time of day is written.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, strum_macros::EnumCount)]
#[repr(u8)]
pub enum TimePrecision {
    /// `9 PM`, `21`
    Hour = 0,
    /// `9:41 PM`, `21:41`
    Minute = 1,
    /// `9:41:30 PM`, `21:41:30`
    Second = 2,
}

impl TryFrom<u32> for TimePrecision {
    type Error = u32;

    fn try_from(tag: u32) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Hour),
            1 => Ok(Self::Minute),
            2 => Ok(Self::Second),
            _ => Err(tag),
        }
    }
}

#[cfg(test)]
mod tests;
