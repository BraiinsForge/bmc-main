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

//! Whether a pattern has a shape a figure can use, read as ICU4X reads it.

use bmc_shared_utils::typography::only_direction_marks;
use icu_pattern::{DoublePlaceholderPattern, ParserOptions, PatternItem, SinglePlaceholderPattern};

/// Far past any pattern CLDR writes, and far under 28 KiB:
/// icu_pattern 0.5.1 parses a two-number pattern whose second number lies past that,
/// then trips the `debug_assert!` in `Pattern::try_from_str`
/// when `DoublePlaceholder::validate_store` refuses what it parsed.
const MAX_PATTERN_BYTES: usize = 1_024;

fn within_bounds(pattern: &str) -> Result<&str, &'static str> {
    if pattern.len() > MAX_PATTERN_BYTES {
        return Err("longer than any pattern a figure uses");
    }
    Ok(pattern)
}

/// Why a pattern lacks a shape, if it does.
pub(crate) type Shape = fn(&str) -> Result<(), &'static str>;

fn marks_only<K>(item: &PatternItem<'_, K>) -> bool {
    match item {
        PatternItem::Literal(text) => only_direction_marks(text),
        PatternItem::Placeholder(_) => false,
    }
}

/// `items` without text of nothing but direction marks at either end,
/// as Hebrew's currency pattern opens with: a figure's pieces carry no direction of their own.
pub fn inside_end_marks<'a, K>(
    items: impl Iterator<Item = PatternItem<'a, K>>,
) -> Vec<PatternItem<'a, K>> {
    let mut items: Vec<_> = items.collect();
    while items.last().is_some_and(marks_only) {
        items.pop();
    }
    let leading = items.iter().take_while(|item| marks_only(item)).count();
    items.split_off(leading)
}

fn placeholders<'a, K>(items: impl Iterator<Item = PatternItem<'a, K>>) -> usize {
    items
        .filter(|item| matches!(item, PatternItem::Placeholder(_)))
        .count()
}

fn single(pattern: &str) -> Result<Box<SinglePlaceholderPattern>, &'static str> {
    let parsed =
        SinglePlaceholderPattern::try_from_str(within_bounds(pattern)?, ParserOptions::default())
            .map_err(|_| "not a pattern of one number")?;
    match placeholders(parsed.iter()) {
        1 => Ok(parsed),
        _ => Err("no number in it"),
    }
}

/// Whether `pattern` is text alone, as Swedish's `br. dsk` for one imperial dessert spoon.
#[must_use]
pub fn numberless(pattern: &str) -> bool {
    within_bounds(pattern)
        .ok()
        .and_then(|pattern| {
            SinglePlaceholderPattern::try_from_str(pattern, ParserOptions::default()).ok()
        })
        .is_some_and(|parsed| placeholders(parsed.iter()) == 0)
}

/// `G{0}`, `{0}²`, `北纬{0}°`: one number, whatever text is around it.
pub(crate) fn one_number(pattern: &str) -> Result<(), &'static str> {
    single(pattern).map(drop)
}

/// `{0}/h`: one number with its text to one side,
/// as a per-unit form trails what it divides.
pub(crate) fn one_number_one_side(pattern: &str) -> Result<(), &'static str> {
    // Empty text is no item, so the number and one side's text are at most two.
    match inside_end_marks(single(pattern)?.iter()).len() {
        ..=2 => Ok(()),
        _ => Err("text on both sides of its number"),
    }
}

/// One of ICU4X's currency patterns, safe to read.
///
/// # Errors
/// Why reading the pattern would trip ICU4X's own checks.
pub fn readable_currency(pattern: &DoublePlaceholderPattern) -> Result<(), &'static str> {
    if placeholders_in_text(pattern) {
        Ok(())
    } else {
        Err("a placeholder off its text's character boundaries")
    }
}

/// Whether each placeholder of a stored pattern lands on a character boundary of its text.
/// icu_pattern 0.5.1's `DoublePlaceholder::validate_store` bounds only the second offset,
/// leaves the first unbounded when the second is 0, and checks neither against boundaries.
/// Iterating a store that misses one trips the `debug_assert!`s
/// in `DoublePlaceholderPatternIterator`.
fn placeholders_in_text(pattern: &DoublePlaceholderPattern) -> bool {
    let store: &str = &pattern.store;
    let mut chars = store.chars();
    let (Some(first), Some(second)) = (chars.next(), chars.next()) else {
        return false;
    };
    let text_starts = first.len_utf8() + second.len_utf8();
    [first, second].into_iter().all(|placeholder| {
        // The key is the low bit, the rest one past
        // its byte offset into the text, 0 for none.
        usize::try_from(u32::from(placeholder) >> 1)
            .is_ok_and(|offset| offset == 0 || store.is_char_boundary(text_starts + offset - 1))
    })
}

/// `{0}–{1}`, `{0}/{1}`: two numbers.
pub(crate) fn two_numbers(pattern: &str) -> Result<(), &'static str> {
    let parsed =
        DoublePlaceholderPattern::try_from_str(within_bounds(pattern)?, ParserOptions::default())
            .map_err(|_| "not a pattern of two numbers")?;
    match placeholders(parsed.iter()) {
        2 => Ok(()),
        _ => Err("fewer than two numbers in it"),
    }
}
