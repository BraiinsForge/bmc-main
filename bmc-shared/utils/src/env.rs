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

//! Knobs read from the environment, which on-device tests set.

use std::time::Duration;

/// A period set in whole seconds by the environment variable `var`;
/// unset, zero or unparsable reads as `None`.
#[must_use]
pub fn period_secs(var: &str) -> Option<Duration> {
    parse_period_secs(&std::env::var(var).ok()?)
}

fn parse_period_secs(value: &str) -> Option<Duration> {
    value
        .parse::<u64>()
        .ok()
        .filter(|&secs| secs > 0)
        .map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_seconds_set_the_period() {
        assert_eq!(parse_period_secs("90"), Some(Duration::from_secs(90)));
    }

    #[test]
    fn zero_keeps_the_default_rather_than_a_period_that_never_waits() {
        assert_eq!(parse_period_secs("0"), None);
    }

    #[test]
    fn a_value_that_is_not_whole_seconds_keeps_the_default() {
        assert_eq!(parse_period_secs("30s"), None);
    }
}
