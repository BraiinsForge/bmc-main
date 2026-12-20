// Copyright (C) 2025  Braiins Systems s.r.o.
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

use formato::{FormatOptions, Formato};
use serde::{Deserialize, Serialize};

use crate::typography::NBSP;

#[derive(Copy, Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum NumberFormat {
    #[default]
    SpaceGroupCommaDecimal, // 1 234 567,89
    CommaGroupDotDecimal, // 1,234,567.89
    DotGroupCommaDecimal, // 1.234.567,89
    SpaceGroupDotDecimal, // 1 234 567.89
}

/// How the owner writes a number's digits: in one fixed format,
/// or as the device language writes them.
///
/// Stored as a single name: `FollowLanguage`, or a fixed format's own.
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum NumberStyle {
    /// The language's digits, grouping and signs.
    FollowLanguage,
    /// The owner's fixed format: its grouping, its point and its rounding,
    /// half away from zero, with a plain `-` and `+`.
    #[serde(untagged)]
    Fixed(NumberFormat),
}

impl Default for NumberStyle {
    fn default() -> Self {
        Self::Fixed(NumberFormat::default())
    }
}

/// The most decimals a number is written to, as many as a figure's wire byte holds.
/// A widget may ask for any count, and the pattern spelling them out is allocated in full.
pub const MAX_DECIMALS: usize = 255;

impl NumberFormat {
    /// `number` to `precision` decimals, held to [`MAX_DECIMALS`].
    #[expect(clippy::needless_pass_by_value)]
    pub fn format_number<T: Formato>(self, number: T, precision: usize) -> String {
        let precision = precision.min(MAX_DECIMALS);
        // A non-breaking space groups thousands so a number never wraps mid-value in the UI.
        let (group_sep, decimal_sep) = match self {
            NumberFormat::SpaceGroupCommaDecimal => (NBSP, ","),
            NumberFormat::CommaGroupDotDecimal => (",", "."),
            NumberFormat::DotGroupCommaDecimal => (".", ","),
            NumberFormat::SpaceGroupDotDecimal => (NBSP, "."),
        };

        let options = FormatOptions::new()
            .with_thousands(group_sep)
            .with_decimal(decimal_sep);

        let pattern = if precision == 0 {
            "#,##0".to_owned()
        } else {
            format!("#,##0.{}", "0".repeat(precision))
        };

        let formatted = number.formato_ops(&pattern, &options);
        // Zero has no sign, but `formato` keeps the minus
        // of a negative value that rounds to it.
        match formatted.strip_prefix('-') {
            Some(magnitude) if !magnitude.bytes().any(|b| matches!(b, b'1'..=b'9')) => {
                magnitude.to_owned()
            }
            _ => formatted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_space_group_comma_decimal() {
        let number = 1234567.89;
        let format = NumberFormat::SpaceGroupCommaDecimal;
        let result = format.format_number(number, 2);
        assert_eq!(result, format!("1{NBSP}234{NBSP}567,89"));
    }

    #[test]
    fn test_comma_group_dot_decimal() {
        let number = 1234567.089;
        let format = NumberFormat::CommaGroupDotDecimal;
        let result = format.format_number(number, 3);
        assert_eq!(result, "1,234,567.089");
    }

    #[test]
    fn a_count_past_the_cap_is_written_to_the_cap() {
        let written = NumberFormat::CommaGroupDotDecimal.format_number(1.5, usize::MAX);
        assert_eq!(written.split('.').nth(1).map(str::len), Some(MAX_DECIMALS));
    }

    #[test]
    fn test_dot_group_comma_decimal() {
        let number = 1234567.89;
        let format = NumberFormat::DotGroupCommaDecimal;
        let result = format.format_number(number, 2);
        assert_eq!(result, "1.234.567,89");
    }

    #[test]
    fn test_space_group_dot_decimal() {
        let number = 1234567.89;
        let format = NumberFormat::SpaceGroupDotDecimal;
        let result = format.format_number(number, 3);
        assert_eq!(result, format!("1{NBSP}234{NBSP}567.890"));

        let number = 0_u64;
        let format = NumberFormat::SpaceGroupDotDecimal;
        let result = format.format_number(number, 2);
        assert_eq!(result, "0.00");

        let number = 1234567_u64;
        let format = NumberFormat::SpaceGroupDotDecimal;
        let result = format.format_number(number, 0);
        assert_eq!(result, format!("1{NBSP}234{NBSP}567"));

        let number = 1234567_f64;
        let format = NumberFormat::SpaceGroupDotDecimal;
        let result = format.format_number(number, 1);
        assert_eq!(result, format!("1{NBSP}234{NBSP}567.0"));
    }

    #[test]
    fn test_decimal_precision() {
        let number = 0.125672;
        let format = NumberFormat::SpaceGroupDotDecimal;
        let result = format.format_number(number, 5);
        assert_eq!(result, "0.12567");

        let number = 0.125676;
        let format = NumberFormat::SpaceGroupDotDecimal;
        let result = format.format_number(number, 5);
        assert_eq!(result, "0.12568");
    }

    #[test]
    fn a_negative_value_that_rounds_to_zero_reads_as_zero() {
        let format = NumberFormat::SpaceGroupCommaDecimal;
        assert_eq!(format.format_number(-0.2, 0), "0");
        assert_eq!(format.format_number(-0.004, 2), "0,00");
        assert_eq!(format.format_number(-0.0, 1), "0,0");
    }

    #[test]
    fn a_negative_value_away_from_zero_keeps_its_sign() {
        let format = NumberFormat::SpaceGroupCommaDecimal;
        assert_eq!(format.format_number(-0.6, 0), "-1");
        assert_eq!(format.format_number(-0.06, 1), "-0,1");
        assert_eq!(format.format_number(-1234.5, 1), format!("-1{NBSP}234,5"));
    }
}
